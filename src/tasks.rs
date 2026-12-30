//! Copying, moving, deleting, renaming, exporting and converting photos, one
//! job after the other.
//!
//! A thread works on the jobs in line and notes what comes of every photo.
//! The app draws those notes at any time, and takes over the changes when it
//! gets to it. So the work goes on while the window is minimized.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::copier::{self, Parcel, Watch};
use crate::develop::{self, Recipe};
use crate::files::{self, Move, PhotoFiles, Steps, file_name, is_shared, sidecar};
use crate::log;
use crate::system;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    #[default]
    Copy,
    Move,
    Delete,
    Rename,
    /// Gives photos their old names back.
    Undo,
    Export,
    /// UV/IR Convert.
    Convert,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Copy => "Copy",
            Op::Move => "Move",
            Op::Delete => "Delete",
            Op::Rename => "Rename",
            Op::Undo => "Undo rename",
            Op::Export => "Export",
            Op::Convert => "Convert",
        }
    }

    pub fn doing(self) -> &'static str {
        match self {
            Op::Copy => "Copying",
            Op::Move => "Moving",
            Op::Delete => "Deleting",
            Op::Rename => "Renaming",
            Op::Undo => "Taking back names",
            Op::Export => "Exporting",
            Op::Convert => "Converting",
        }
    }

    pub fn done(self) -> &'static str {
        match self {
            Op::Copy => "Copied",
            Op::Move => "Moved",
            Op::Delete => "Deleted",
            Op::Rename | Op::Undo => "Renamed",
            Op::Export => "Exported",
            Op::Convert => "Converted",
        }
    }

    pub fn is_copying(self) -> bool {
        matches!(self, Op::Copy | Op::Move)
    }

    /// Whether it makes new files from photos and only reads those.
    pub fn is_making(self) -> bool {
        matches!(self, Op::Export | Op::Convert)
    }
}

/// What gets deleted of a photo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    #[default]
    All,
    Jpeg,
    Raw,
    /// An `.xmp` file whose photo is gone.
    Stray,
}

/// A photo in a job, as it was when the job was made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub files: PhotoFiles,
    pub name: String,
    pub bytes: u64,
    /// When it was taken, in milliseconds, to know it again.
    pub time: i64,
    /// For copying and moving: its new path at each place. For exporting and
    /// converting the file that gets made.
    pub to: Vec<PathBuf>,
    pub replace: bool,
    /// For renaming.
    pub stem: String,
    pub part: Part,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum State {
    #[default]
    Waiting,
    Working,
    Checking,
    Done,
    Failed(String),
    /// Not begun when the job was stopped.
    Left,
}

/// A file of a photo in the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileLine {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    pub sum: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub name: String,
    pub files: Vec<FileLine>,
    pub state: State,
}

/// All there is to tell about a job, while it runs and later.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub op: Op,
    pub check: bool,
    /// Whether deleted files are gone, and not in the Recycle Bin.
    pub for_good: bool,
    /// What of the photos gets deleted.
    pub part: Part,
    /// By the clock on the wall.
    pub began: i64,
    pub ended: i64,
    /// How long it worked, without pauses.
    pub ms: u64,
    pub from: Vec<PathBuf>,
    pub to: Vec<PathBuf>,
    pub bytes: u64,
    pub lines: Vec<Line>,
    /// Speed over time: when, in seconds of work, and bytes or photos a second.
    pub speeds: Vec<[f32; 2]>,
    /// When, and what.
    pub log: Vec<(i64, String)>,
    /// What it did, since when, and after how much work in milliseconds.
    pub steps: Vec<(String, i64, u64)>,
    /// What is left to do, if anything.
    pub rest: Vec<Item>,
    /// How files are made, and how many at once.
    pub recipe: Option<Recipe>,
    pub at_once: usize,
}

impl Record {
    pub fn count(&self, is: impl Fn(&State) -> bool) -> usize {
        self.lines.iter().filter(|l| is(&l.state)).count()
    }

    /// Moved within one drive: the files stay where they are and only get a
    /// new path, so nothing is copied or checked.
    pub fn is_local(&self) -> bool {
        let mut roots = self.from.iter().chain(&self.to).map(|path| system::root(path));
        let first = roots.next();
        self.op == Op::Move && !self.to.is_empty() && roots.all(|root| Some(root) == first)
    }

    pub fn done(&self) -> usize {
        self.count(|s| *s == State::Done)
    }

    pub fn failed(&self) -> usize {
        self.count(|s| matches!(s, State::Failed(_)))
    }

    fn say(&mut self, text: impl Into<String>) {
        self.log.push((system::now(), text.into()));
    }

    fn step(&mut self, text: impl Into<String>) {
        self.steps.push((text.into(), system::now(), self.ms));
    }
}

/// A photo, its file before, and where it is now, if it still is.
type News = (usize, PathBuf, Option<PhotoFiles>);

/// How a job stands right now.
#[derive(Default)]
pub struct Live {
    pub record: Record,
    pub is_running: bool,
    pub is_over: bool,
    /// The photo it is at.
    pub at: Option<usize>,
    /// The drive it waits for.
    pub lost: Option<String>,
    /// Bytes or photos worked on, of so many. Checked bytes count again.
    pub work: u64,
    pub all_work: u64,
    /// Bytes written of the photo it is at.
    pub part: u64,
    /// Work on the photo it is at.
    pub part_work: u64,
    /// Bytes per second just now, or photos.
    pub speed: f32,
    /// Where the files are now, which other jobs may have changed.
    files: Vec<PhotoFiles>,
    /// Photos whose changes the app has not taken over yet.
    news: Vec<News>,
    /// Grows with every change to a photo.
    pub version: u64,
    since: Option<Instant>,
    measured: (u64, u64),
}

impl Live {
    /// Where a photo is by now.
    pub fn path(&self, item: usize) -> &PathBuf {
        &self.files[item].main
    }

    /// Milliseconds of work so far.
    pub fn ms(&self) -> u64 {
        self.record.ms + self.since.map_or(0, |s| s.elapsed().as_millis() as u64)
    }

    pub fn share(&self) -> f32 {
        if self.all_work == 0 { 0.0 } else { ((self.work + self.part_work) as f32 / self.all_work as f32).min(1.0) }
    }

    /// Seconds until it is done, once that can be told.
    pub fn left(&self) -> Option<f32> {
        let (ms, share) = (self.ms(), self.share());
        (ms > 1500 && share > 0.0).then(|| ms as f32 / 1000.0 * (1.0 - share) / share)
    }

    /// Bytes of photos that are done, with what is written of the next.
    pub fn bytes(&self) -> u64 {
        let done = self.record.lines.iter().filter(|l| matches!(l.state, State::Done));
        done.flat_map(|l| &l.files).map(|f| f.bytes).sum::<u64>() + self.part
    }

    fn hold(&mut self) {
        self.record.ms = self.ms();
        self.since = None;
    }

    fn go(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    fn set(&mut self, photo: usize, state: State) {
        self.record.lines[photo].state = state;
        self.version += 1;
    }

    /// Notes the speed, several times a second.
    fn measure(&mut self, is_last: bool) {
        const EVERY: u64 = 100;
        /// How long a change takes to show, so that blocks don't make it jump.
        const SMOOTH: f32 = 450.0;
        /// This many of the newest stay as they are.
        const KEPT: usize = 700;
        let (ms, work) = (self.ms(), self.work + self.part_work);
        let (at, before) = self.measured;
        // a moment too short to tell anything, unless there is nothing else
        let is_enough = ms >= at + EVERY / 2 || (self.record.speeds.is_empty() && ms > at);
        if ms < at + EVERY && !(is_last && is_enough) {
            return;
        }
        self.measured = (ms, work);
        let twice = if self.record.check && self.record.op.is_copying() { 2.0 } else { 1.0 };
        let took = (ms - at) as f32;
        let speed = work.saturating_sub(before) as f32 / twice / took * 1000.0;
        let share = 1.0 - (-took / SMOOTH).exp();
        if self.record.op.is_making() {
            // one photo takes seconds, so only their average tells something
            self.speed = work as f32 / ms as f32 * 1000.0;
        } else {
            self.speed = if self.speed == 0.0 { speed } else { self.speed + (speed - self.speed) * share };
        }
        let speeds = &mut self.record.speeds;
        speeds.push([ms as f32 / 1000.0, self.speed]);
        if speeds.len() > 3 * KEPT {
            // of the older ones half as many are enough for the drawing
            let new = speeds.split_off(speeds.len() - KEPT);
            let pairs = speeds.chunks(2).map(|p| match p {
                [a, b] => [b[0], (a[1] + b[1]) / 2.0],
                _ => p[0],
            });
            *speeds = pairs.chain(new).collect();
        }
    }
}

pub struct Job {
    pub number: u64,
    pub op: Op,
    pub check: bool,
    pub for_good: bool,
    /// Whether it was started without the File Operations page.
    pub is_quick: bool,
    pub items: Vec<Item>,
    pub recipe: Option<Recipe>,
    /// How many photos are worked on at once.
    pub at_once: usize,
    /// The drives of the originals and the copies.
    pub drives: Vec<PathBuf>,
    pub live: Mutex<Live>,
    is_paused: AtomicBool,
    is_stopped: AtomicBool,
}

impl Job {
    pub fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }

    pub fn pause(&self, on: bool) {
        if self.is_paused.swap(on, Ordering::Relaxed) != on {
            let mut live = self.live();
            live.record.say(if on { "Paused" } else { "Going on" });
            if on {
                live.speed = 0.0;
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::Relaxed)
    }

    /// Ends the job after the photo it is at.
    pub fn stop(&self) {
        self.is_stopped.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::Relaxed)
    }

    /// What its photos are called: "photo", "file", "JPEG" or "RAW".
    pub fn unit(&self) -> &'static str {
        unit(self.items.first().map_or(Part::All, |i| i.part))
    }
}

pub fn unit(part: Part) -> &'static str {
    match part {
        Part::All => "photo",
        Part::Jpeg => "JPEG",
        Part::Raw => "RAW",
        Part::Stray => "file",
    }
}

/// What a new job should do.
#[derive(Clone, Debug, Default)]
pub struct Order {
    pub op: Op,
    pub check: bool,
    pub for_good: bool,
    pub is_quick: bool,
    pub items: Vec<Item>,
    /// The folders photos go to, for show.
    pub to: Vec<PathBuf>,
    /// For exporting and converting.
    pub recipe: Option<Recipe>,
    pub at_once: usize,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Queue {
    running: Option<Arc<Job>>,
    waiting: VecDeque<Arc<Job>>,
    /// Those with news the app has not seen yet, the running one apart.
    over: Vec<Arc<Job>>,
    is_closed: bool,
}

#[derive(Default)]
struct Shared {
    line: Mutex<Queue>,
    wake: Condvar,
    /// Photos with marks that still have to be saved.
    unsaved: Mutex<HashSet<PathBuf>>,
    saved: Condvar,
    ctx: egui::Context,
}

/// The jobs that run and wait.
pub struct Tasks {
    shared: Arc<Shared>,
    count: u64,
}

/// What a job changed: the photo as it was, and where it is now.
pub struct Change {
    pub job: Arc<Job>,
    pub item: usize,
    pub old: PathBuf,
    /// Nothing if it is gone.
    pub files: Option<PhotoFiles>,
}

impl Drop for Tasks {
    fn drop(&mut self) {
        lock(&self.shared.line).is_closed = true;
        self.shared.wake.notify_all();
    }
}

impl Tasks {
    pub fn start(ctx: egui::Context) -> Tasks {
        let shared = Arc::new(Shared { ctx, ..Default::default() });
        let own = shared.clone();
        thread::spawn(move || work(&own));
        Tasks { shared, count: 0 }
    }

    pub fn add(&mut self, order: Order) -> Arc<Job> {
        self.count += 1;
        let job = Arc::new(new_job(self.count, order));
        lock(&self.shared.line).waiting.push_back(job.clone());
        self.shared.wake.notify_all();
        job
    }

    pub fn running(&self) -> Option<Arc<Job>> {
        lock(&self.shared.line).running.clone()
    }

    /// The running job and those in line.
    pub fn all(&self) -> Vec<Arc<Job>> {
        let line = lock(&self.shared.line);
        line.running.iter().chain(&line.waiting).cloned().collect()
    }

    pub fn is_busy(&self) -> bool {
        let line = lock(&self.shared.line);
        line.running.is_some() || !line.waiting.is_empty() || !line.over.is_empty()
    }

    /// Takes a job out of the line.
    pub fn drop_waiting(&self, number: u64) -> Option<Arc<Job>> {
        let mut line = lock(&self.shared.line);
        let at = line.waiting.iter().position(|j| j.number == number)?;
        line.waiting.remove(at)
    }

    /// Lets a job go before the others in line.
    pub fn put_next(&self, number: u64) {
        let mut line = lock(&self.shared.line);
        if let Some(at) = line.waiting.iter().position(|j| j.number == number)
            && let Some(job) = line.waiting.remove(at)
        {
            line.waiting.push_front(job);
        }
    }

    /// Ends the running job soon, and takes all others out of the line.
    /// Returns those.
    pub fn stop_all(&self) -> Vec<Arc<Job>> {
        let mut line = lock(&self.shared.line);
        if let Some(job) = &line.running {
            job.stop();
        }
        line.waiting.drain(..).collect()
    }

    /// Tells which photos still wait for their marks to be saved.
    pub fn set_unsaved(&self, photos: HashSet<PathBuf>) {
        let mut unsaved = lock(&self.shared.unsaved);
        if *unsaved != photos {
            *unsaved = photos;
            self.shared.saved.notify_all();
        }
    }

    pub fn is_unsaved(&self) -> bool {
        !lock(&self.shared.unsaved).is_empty()
    }

    /// Changes since the last time, and jobs that ended.
    pub fn news(&self) -> (Vec<Change>, Vec<Arc<Job>>) {
        let (jobs, over) = {
            let mut line = lock(&self.shared.line);
            let over = std::mem::take(&mut line.over);
            (over.iter().chain(&line.running).cloned().collect::<Vec<_>>(), over)
        };
        let mut changes = Vec::new();
        for job in jobs {
            let news = std::mem::take(&mut job.live().news);
            changes.extend(news.into_iter().map(|(item, old, files)| Change { job: job.clone(), item, old, files }));
        }
        (changes, over)
    }

    /// Files that jobs in line will write, in lowercase, and the photos they
    /// are copies of.
    pub fn reserved(&self) -> HashMap<String, PathBuf> {
        let mut found = HashMap::new();
        for job in self.all().iter().filter(|j| j.op.is_copying() || j.op.is_making()) {
            let live = job.live();
            for (n, item) in job.items.iter().enumerate() {
                if matches!(live.record.lines[n].state, State::Done | State::Failed(_)) {
                    continue;
                }
                if job.op.is_making() {
                    found.extend(item.to.iter().map(|to| (to.to_string_lossy().to_lowercase(), item.files.main.clone())));
                    continue;
                }
                for (_, to) in targets(item, &live.files[n]).into_iter().flat_map(|(from, to)| {
                    to.into_iter().map(move |to| (from.clone(), to))
                }) {
                    found.insert(to.to_string_lossy().to_lowercase(), item.files.main.clone());
                }
            }
        }
        found
    }
}

/// The deepest folders that hold all of these, one for each drive.
pub fn common(folders: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let root = system::root(&folder);
        match found.iter_mut().find(|f| system::root(f) == root) {
            Some(first) => {
                *first = first.ancestors().find(|a| folder.starts_with(a)).unwrap_or(first).to_owned();
            }
            None => found.push(folder),
        }
    }
    found
}

fn new_job(number: u64, order: Order) -> Job {
    let Order { op, check, for_good, is_quick, items, to, recipe, at_once } = order;
    let folder = |p: &PathBuf| p.parent().unwrap_or(Path::new("")).to_owned();
    let line = |item: &Item| Line {
        name: item.name.clone(),
        files: vec![FileLine {
            from: item.files.main.clone(),
            to: item.to.first().cloned().unwrap_or_default(),
            bytes: item.bytes,
            sum: None,
        }],
        state: State::Waiting,
    };
    let from = common(items.iter().map(|i| folder(&i.files.main)));
    let mut drives: Vec<PathBuf> = from.iter().chain(&to).map(|f| system::root(f)).collect();
    drives.sort();
    drives.dedup();
    let bytes = items.iter().map(|i| i.bytes).sum();
    let live = Live {
        files: items.iter().map(|i| i.files.clone()).collect(),
        all_work: if op.is_copying() { bytes * if check { 2 } else { 1 } } else { items.len() as u64 },
        record: Record {
            op,
            check,
            for_good,
            part: items.first().map_or(Part::All, |i| i.part),
            from,
            to,
            bytes,
            lines: items.iter().map(line).collect(),
            recipe,
            at_once,
            ..Record::default()
        },
        ..Live::default()
    };
    Job {
        number,
        op,
        check,
        for_good,
        is_quick,
        items,
        recipe,
        at_once,
        drives,
        live: Mutex::new(live),
        is_paused: AtomicBool::new(false),
        is_stopped: AtomicBool::new(false),
    }
}

/// The files of a photo, and where each goes at every place.
fn targets(item: &Item, files: &PhotoFiles) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let ending = |path: &Path| path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let to = |path: &PathBuf| {
        let name = |to: &PathBuf| to.with_file_name(format!("{}.{}", files::stem_of(to), ending(path)));
        (path.clone(), item.to.iter().map(name).collect())
    };
    files.all().iter().map(to).collect()
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

// ---- the thread

fn work(shared: &Shared) {
    loop {
        let job = {
            let mut line = lock(&shared.line);
            loop {
                if let Some(job) = line.waiting.pop_front() {
                    line.running = Some(job.clone());
                    break job;
                }
                system::keep_awake(false);
                if line.is_closed {
                    return;
                }
                line = shared.wake.wait(line).unwrap_or_else(|e| e.into_inner());
            }
        };
        system::keep_awake(true);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(shared, &job)));
        if done.is_err() {
            job.live().record.say("Something went wrong in NIPP, see its log file");
        }
        finish(&job);
        let mut line = lock(&shared.line);
        follow(&job, &line.waiting);
        line.running = None;
        line.over.push(job);
        drop(line);
        shared.ctx.request_repaint();
    }
}

/// Tells jobs in line where photos are after this one.
fn follow(job: &Job, waiting: &VecDeque<Arc<Job>>) {
    let live = job.live();
    if job.op == Op::Copy || job.op.is_making() || waiting.is_empty() {
        return;
    }
    let now: HashMap<&Path, &PhotoFiles> =
        job.items.iter().zip(&live.files).map(|(item, now)| (&*item.files.main, now)).collect();
    for other in waiting {
        for files in &mut other.live().files {
            if let Some(now) = now.get(&*files.main) {
                *files = (*now).clone();
            }
        }
    }
}

fn run(shared: &Shared, job: &Job) {
    {
        let mut live = job.live();
        live.is_running = true;
        live.record.began = system::now();
        const MOVING: &str = if cfg!(windows) { "Moving to the Recycle Bin" } else { "Moving to the Trash" };
        let what = if job.op == Op::Delete && !job.for_good { MOVING } else { job.op.doing() };
        live.record.step(what);
        let show = |all: &[PathBuf]| all.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" and ");
        let (from, to) = (show(&live.record.from), show(&live.record.to));
        live.record.say(format!("{what} {}", crate::facts::count(job.items.len(), job.unit())));
        live.record.say(format!("From {from}"));
        if !to.is_empty() {
            live.record.say(format!("To {to}"));
        }
        if let Some(recipe) = &job.recipe {
            live.record.say(recipe.in_words());
        }
        if job.op.is_copying() {
            let text = if job.check { "Verify on: every copy is read back and compared" } else { "Verify off" };
            live.record.say(text);
        }
        log::write(&format!(
            "{} {} photos from {from}{}{}",
            job.op.name(),
            job.items.len(),
            if to.is_empty() { String::new() } else { format!(" to {to}") },
            if job.check { ", verified" } else { "" }
        ));
        live.go();
    }
    let work = Work { shared, job, cards: system::volumes(), last: Mutex::new(Instant::now()) };
    match job.op {
        Op::Copy | Op::Move => work.copy(),
        Op::Delete => work.delete(),
        Op::Rename | Op::Undo => work.rename(),
        Op::Export | Op::Convert => work.make(),
    }
}

fn finish(job: &Job) {
    let mut live = job.live();
    live.measure(true);
    live.hold();
    live.at = None;
    (live.part, live.part_work) = (0, 0);
    live.record.ended = system::now();
    for n in 0..job.items.len() {
        if !matches!(live.record.lines[n].state, State::Done | State::Failed(_)) {
            live.set(n, State::Left);
        }
    }
    let files = live.files.clone();
    let rest = |(n, item): (usize, &Item)| {
        let is_done = live.record.lines[n].state == State::Done;
        (!is_done).then(|| Item { files: files[n].clone(), ..item.clone() })
    };
    live.record.rest = job.items.iter().enumerate().filter_map(rest).collect();
    let (done, failed) = (live.record.done(), live.record.failed());
    let left = job.items.len() - done - failed;
    let mut text = format!("{} {}", job.op.done(), crate::facts::count(done, job.unit()));
    if failed > 0 {
        text += &format!(", {failed} failed");
    }
    if left > 0 {
        text += &format!(", {left} left as they were");
    }
    log::write(&format!("done: {text}, {:.1} s", live.record.ms as f32 / 1000.0));
    live.record.step(if left > 0 { "Stopped" } else { "Done" });
    live.record.say(text);
    live.is_running = false;
    live.is_over = true;
    live.version += 1;
}

struct Work<'a> {
    shared: &'a Shared,
    job: &'a Job,
    /// The cards that were there at the start.
    cards: Vec<system::Volume>,
    /// When the app was last told to draw.
    last: Mutex<Instant>,
}

impl Work<'_> {
    fn show(&self) {
        let mut last = lock(&self.last);
        if last.elapsed() > Duration::from_millis(60) {
            *last = Instant::now();
            self.shared.ctx.request_repaint();
        }
    }

    /// Waits while the job is paused. `false` if it was stopped.
    fn wait_while_paused(&self) -> bool {
        if self.job.is_paused() && !self.job.is_stopped() {
            self.job.live().hold();
            self.shared.ctx.request_repaint();
            while self.job.is_paused() && !self.job.is_stopped() {
                thread::sleep(Duration::from_millis(40));
            }
            self.job.live().go();
        }
        !self.job.is_stopped()
    }

    /// Waits until the marks of this photo are on disk.
    fn wait_for_marks(&self, main: &Path) {
        const LONGEST: Duration = Duration::from_secs(8);
        let unsaved = lock(&self.shared.unsaved);
        if unsaved.contains(main) {
            self.shared.ctx.request_repaint();
            let waited = self.shared.saved.wait_timeout_while(unsaved, LONGEST, |all| all.contains(main));
            if waited.is_ok_and(|(_, time)| time.timed_out()) {
                log::write(&format!("ERROR the marks of {} were not saved in time", main.display()));
            }
        }
    }

    fn begun(&self, photo: usize) {
        let mut live = self.job.live();
        live.at = Some(photo);
        (live.part, live.part_work) = (0, 0);
        live.set(photo, State::Working);
        drop(live);
        self.show();
    }

    /// `files` is where the photo is now, or nothing if it is gone.
    fn ended(&self, photo: usize, result: Result<(), String>, files: Option<Option<PhotoFiles>>) {
        let mut live = self.job.live();
        let live = &mut *live;
        let all = if self.job.op.is_copying() {
            self.job.items[photo].bytes * if self.job.check { 2 } else { 1 }
        } else {
            1
        };
        live.work += all;
        (live.part, live.part_work) = (0, 0);
        live.measure(false);
        let state = match result {
            Ok(()) => State::Done,
            Err(why) => {
                let name = &self.job.items[photo].name;
                log::write(&format!("ERROR {} {name}: {why}", self.job.op.name()));
                live.record.say(format!("! {name}: {why}"));
                State::Failed(why)
            }
        };
        if let Some(files) = files {
            let old = live.files[photo].main.clone();
            if let Some(files) = &files {
                live.files[photo] = files.clone();
            }
            live.news.push((photo, old, files));
        }
        live.set(photo, state);
        self.show();
    }

    fn files(&self, photo: usize) -> PhotoFiles {
        self.job.live().files[photo].clone()
    }

    // ---- copying and moving

    fn copy(&self) {
        let job = self.job;
        let is_near = |n: &usize| {
            let item = &job.items[*n];
            let on = |path: &Path| system::root(path);
            job.op == Op::Move && item.to.len() == 1 && on(&item.files.main) == on(&item.to[0])
        };
        // within a drive the files only get another place in its list
        let (near, far): (Vec<usize>, Vec<usize>) = (0..job.items.len()).partition(|n| is_near(n));
        let mut far = far;
        for n in near {
            if !self.may_go_on() {
                return;
            }
            self.wait_for_marks(&self.files(n).main);
            self.begun(n);
            let parcel = self.parcel(n);
            let raw = self.files(n).main;
            let moved = copier::move_within(&parcel, &|path| is_shared(path, &raw));
            match moved {
                Ok(()) => self.ended(n, Ok(()), Some(Some(self.new_files(n)))),
                // folders can lead to another drive
                Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                    self.job.live().set(n, State::Waiting);
                    far.push(n);
                }
                Err(e) => self.ended(n, Err(copier::in_words(&e)), None),
            }
        }
        if far.is_empty() {
            return;
        }
        let parcel = |n: usize| {
            self.wait_for_marks(&self.files(n).main);
            self.parcel(n)
        };
        let finish = |_: usize, parcel: &Parcel| {
            if job.op == Op::Copy {
                return Ok(());
            }
            // the copies are there and match, now the originals can go
            let Some(raw) = parcel.files.first() else { return Ok(()) };
            // the photo itself goes last, as the others say little without it
            for path in parcel.files.iter().rev() {
                if is_shared(path, raw) {
                    continue;
                }
                let mut result = std::fs::remove_file(path);
                while result.is_err() && !job.is_stopped() && self.is_back(parcel) {
                    result = match std::fs::remove_file(path) {
                        // it was gone before the card was taken out
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        result => result,
                    };
                }
                if let Err(e) = result {
                    return Err(format!("It was copied, but the original could not be deleted: {e}"));
                }
            }
            Ok(())
        };
        copier::copy_all(&far, job.check, &parcel, &finish, self);
    }

    fn parcel(&self, n: usize) -> Parcel {
        let item = &self.job.items[n];
        let files = targets(item, &self.files(n));
        let lines = files.iter().map(|(from, to)| FileLine {
            from: from.clone(),
            to: to.first().cloned().unwrap_or_default(),
            bytes: size_of(from),
            sum: None,
        });
        self.job.live().record.lines[n].files = lines.collect();
        let places = (0..item.to.len()).map(|p| files.iter().map(|(_, to)| to[p].clone()).collect()).collect();
        Parcel { files: files.into_iter().map(|(from, _)| from).collect(), places, replace: item.replace }
    }

    /// Where a photo is after it was moved.
    fn new_files(&self, n: usize) -> PhotoFiles {
        let now = |path: &Path| {
            let ending = path.extension().unwrap_or_default().to_string_lossy();
            let to = &self.job.items[n].to[0];
            to.with_file_name(format!("{}.{ending}", files::stem_of(to)))
        };
        let old = self.files(n);
        PhotoFiles { main: now(&old.main), jpeg: old.jpeg.map(|p| now(&p)) }
    }

    /// The drive that is missing, if one is, or has another card in it.
    fn missing(&self) -> Option<PathBuf> {
        let now = system::volumes();
        let is_same = |root: &&PathBuf| {
            let find = |all: &[system::Volume]| all.iter().find(|v| v.root == **root).map(|v| v.serial);
            match find(&self.cards) {
                Some(serial) => find(&now) == Some(serial),
                None => root.is_dir(),
            }
        };
        self.job.drives.iter().find(|root| !is_same(root)).cloned()
    }

    // ---- deleting

    fn delete(&self) {
        for (n, item) in self.job.items.iter().enumerate() {
            if !self.may_go_on() {
                return;
            }
            let photo = self.files(n);
            self.wait_for_marks(&photo.main);
            self.begun(n);
            let (files, main) = match item.part {
                Part::All => (photo.all(), photo.main.clone()),
                Part::Raw => {
                    let marks = Some(sidecar(&photo.main)).filter(|p| p.exists());
                    ([photo.main.clone()].into_iter().chain(marks).collect(), photo.main.clone())
                }
                Part::Jpeg => (photo.jpeg.iter().cloned().collect(), photo.main.clone()),
                Part::Stray => (vec![photo.main.clone()], PathBuf::new()),
            };
            let lines = files.iter().map(|path| FileLine { from: path.clone(), bytes: size_of(path), ..FileLine::default() });
            self.job.live().record.lines[n].files = lines.collect();
            let is_there = files.first().is_some_and(|path| path.exists());
            let result = if !is_there {
                Err("It is not there anymore".to_owned())
            } else if self.job.for_good {
                files::delete(&files, &main, &files::remove_for_good)
            } else {
                files::delete(&files, &main, &system::recycle)
            };
            let left = match item.part {
                Part::All | Part::Stray => None,
                Part::Jpeg => Some(PhotoFiles { main: photo.main, jpeg: None }),
                Part::Raw => photo.jpeg.map(|main| PhotoFiles { main, jpeg: None }),
            };
            let news = result.is_ok().then_some(left);
            self.ended(n, result, news);
        }
    }

    // ---- making files

    /// Makes a new file from each photo, several at once.
    fn make(&self) {
        let job = self.job;
        let cores = thread::available_parallelism().map_or(4, |n| n.get());
        let at_once = job.at_once.clamp(1, 64).min(job.items.len().max(1));
        // each has some work that only one thread can do
        let threads = (cores.div_ceil(at_once) + 1).min(cores);
        let next = AtomicUsize::new(0);
        // how often a drive was missing, so that all in work start over
        let losses = Mutex::new(0);
        thread::scope(|scope| {
            for _ in 0..at_once {
                scope.spawn(|| {
                    while self.may_go_on() {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        if n >= job.items.len() {
                            return;
                        }
                        self.make_one(n, threads, &losses);
                    }
                });
            }
        });
    }

    fn make_one(&self, n: usize, threads: usize, losses: &Mutex<u32>) {
        let photo = self.files(n);
        self.wait_for_marks(&photo.main);
        self.begun(n);
        loop {
            let before = *lock(losses);
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.make_file(n, &photo, threads)));
            let made = made.unwrap_or_else(|_| Err("Something went wrong in NIPP, see its log file".to_owned()));
            if made.is_err() && !self.job.is_stopped() {
                let mut losses = lock(losses);
                if *losses != before {
                    continue;
                }
                if self.is_back(&Parcel::default()) {
                    *losses += 1;
                    if !self.job.is_stopped() {
                        self.job.live().set(n, State::Working);
                        continue;
                    }
                }
            }
            let result = made.map(|bytes| self.job.live().record.lines[n].files[0].bytes = bytes);
            return self.ended(n, result, None);
        }
    }

    /// Returns the size of the new file.
    fn make_file(&self, n: usize, photo: &PhotoFiles, threads: usize) -> Result<u64, String> {
        let item = &self.job.items[n];
        let recipe = self.job.recipe.as_ref().ok_or("It is not known how to make the file")?;
        let to = item.to.first().ok_or("It is not known where the file goes")?;
        let words = |e: std::io::Error| copier::in_words(&e);
        if !item.replace && to.exists() {
            return Err("A file with this name is there by now".to_owned());
        }
        let bytes = std::fs::read(&photo.main).map_err(words)?;
        let now = crate::photo::read_again(photo, 0.0);
        let made = develop::make(bytes, now.form, &now.name, &now.meta, &now.marks, recipe, threads)?;
        let folder = to.parent().ok_or("It is not known where the file goes")?;
        std::fs::create_dir_all(folder).map_err(words)?;
        // half a file never has the final name
        let part = to.with_file_name(format!("{}.nipp-tmp", file_name(to)));
        let write = || {
            let mut file = std::fs::File::create(&part)?;
            std::io::Write::write_all(&mut file, &made)?;
            file.sync_all()?;
            drop(file);
            if !item.replace && to.exists() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(&part, to)
        };
        write().map_err(|e| {
            _ = std::fs::remove_file(&part);
            words(e)
        })?;
        Ok(made.len() as u64)
    }

    // ---- renaming

    fn rename(&self) {
        let all: Vec<PhotoFiles> = self.job.live().files.clone();
        all.iter().for_each(|files| self.wait_for_marks(&files.main));
        let moves: Vec<Move> = all
            .iter()
            .enumerate()
            .map(|(id, files)| Move { id, files: files.clone(), stem: self.job.items[id].stem.clone() })
            .collect();
        for (n, files) in all.iter().enumerate() {
            let to = |path: &PathBuf| {
                let ending = path.extension().unwrap_or_default().to_string_lossy();
                path.with_file_name(format!("{}.{ending}", moves[n].stem))
            };
            let lines =
                files.all().into_iter().map(|p| FileLine { to: to(&p), bytes: size_of(&p), from: p, sum: None });
            self.job.live().record.lines[n].files = lines.collect();
        }
        let changed = files::rename(&moves, self);
        let mut live = self.job.live();
        for (n, files) in changed {
            let old = std::mem::replace(&mut live.files[n], files.clone());
            live.news.push((n, old.main, Some(files)));
        }
    }
}

impl Steps for Work<'_> {
    fn is_stopped(&self) -> bool {
        !self.may_go_on()
    }

    fn begin(&self, id: usize) {
        self.begun(id);
    }

    fn done(&self, id: usize, result: Result<(), String>) {
        self.ended(id, result, None);
    }
}

impl Watch for Work<'_> {
    fn may_go_on(&self) -> bool {
        self.wait_while_paused()
    }

    fn begin(&self, photo: usize) {
        self.begun(photo);
    }

    fn wrote(&self, bytes: u64) {
        let mut live = self.job.live();
        live.part += bytes;
        live.part_work += bytes;
        live.measure(false);
        drop(live);
        self.show();
        self.wait_while_paused();
    }

    fn checked(&self, bytes: u64) {
        let mut live = self.job.live();
        live.part_work += bytes;
        live.measure(false);
    }

    fn checks(&self) {
        let mut live = self.job.live();
        if let Some(at) = live.at {
            live.set(at, State::Checking);
        }
        drop(live);
        self.shared.ctx.request_repaint();
    }

    fn done(&self, photo: usize, result: Result<Vec<u64>, String>) {
        if let Ok(sums) = &result {
            let mut live = self.job.live();
            for (line, sum) in live.record.lines[photo].files.iter_mut().zip(sums) {
                line.sum = Some(*sum);
            }
        }
        let news = match (&result, self.job.op) {
            (Ok(_), Op::Move) => Some(Some(self.new_files(photo))),
            (Ok(_), _) => Some(Some(self.files(photo))),
            _ => None,
        };
        self.ended(photo, result.map(|_| ()), news);
    }

    fn is_back(&self, _: &Parcel) -> bool {
        let Some(gone) = self.missing() else { return false };
        let name = drive_name(&gone);
        {
            let mut live = self.job.live();
            live.hold();
            live.speed = 0.0;
            (live.part, live.part_work) = (0, 0);
            if let Some(at) = live.at.take() {
                live.set(at, State::Waiting);
            }
            live.lost = Some(name.clone());
            live.record.say(format!("{name} was taken out. The photo in work starts over when it is back."));
            live.record.step(format!("Waiting for {name}"));
        }
        log::write(&format!("a job waits for {}", gone.display()));
        self.shared.ctx.request_repaint();
        while self.missing().is_some() {
            if self.job.is_stopped() {
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
        let mut live = self.job.live();
        live.lost = None;
        if !self.job.is_stopped() {
            live.record.say(format!("{name} is back, going on"));
            live.record.step(self.job.op.doing());
            log::write("the drive is back");
        }
        live.go();
        true
    }
}

/// "E:", or the name of the folder a drive is at.
pub fn drive_name(root: &Path) -> String {
    match system::letter(root) {
        Some(letter) => format!("{letter}:"),
        None if root.file_name().is_some() => file_name(root),
        None => root.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nipp-test-{}-task-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("from")).unwrap();
        for file in ["a.ARW", "a.JPG", "a.xmp", "b.ARW", "c.ARW"] {
            fs::write(dir.join("from").join(file), file).unwrap();
        }
        dir
    }

    fn item(dir: &Path, name: &str) -> Item {
        let main = dir.join("from").join(name);
        let jpeg = Some(main.with_extension("JPG")).filter(|p| p.exists());
        Item { files: PhotoFiles { main, jpeg }, name: name.into(), bytes: 5, ..Item::default() }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).into_iter().flatten().map(|e| file_name(&e.unwrap().path())).collect();
        names.sort();
        names
    }

    fn wait(tasks: &Tasks) -> (Vec<Change>, Vec<Arc<Job>>) {
        let (mut changes, mut over) = (Vec::new(), Vec::new());
        for _ in 0..500 {
            let is_busy = tasks.is_busy();
            let news = tasks.news();
            changes.extend(news.0);
            over.extend(news.1);
            if !is_busy {
                return (changes, over);
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("it takes too long");
    }

    #[test]
    fn jobs_run_one_after_the_other_and_follow_the_photos() {
        let dir = folder("line");
        let mut tasks = Tasks::start(egui::Context::default());
        let to = |name: &str| vec![dir.join("to/x").join(name)];
        let order = |op, items: Vec<Item>| Order { op, items, check: true, for_good: true, ..Order::default() };
        // the copy is made of the renamed photo
        tasks.add(order(Op::Rename, vec![Item { stem: "new".into(), ..item(&dir, "a.ARW") }]));
        tasks.add(order(Op::Copy, vec![Item { to: to("copy.ARW"), ..item(&dir, "a.ARW") }]));
        tasks.add(order(Op::Move, vec![Item { to: to("moved.ARW"), ..item(&dir, "b.ARW") }]));
        tasks.add(order(Op::Delete, vec![item(&dir, "c.ARW"), item(&dir, "gone.ARW")]));
        let (changes, over) = wait(&tasks);
        assert_eq!(over.iter().map(|j| j.op).collect::<Vec<_>>(), [Op::Rename, Op::Copy, Op::Move, Op::Delete]);
        assert_eq!(names(&dir.join("from")), ["new.ARW", "new.JPG", "new.xmp"]);
        assert_eq!(names(&dir.join("to/x")), ["copy.ARW", "copy.JPG", "copy.xmp", "moved.ARW"]);
        assert_eq!(fs::read(dir.join("to/x/copy.JPG")).unwrap(), b"a.JPG");
        let now: Vec<Option<String>> = changes.iter().map(|c| c.files.as_ref().map(|f| file_name(&f.main))).collect();
        assert_eq!(now, [Some("new.ARW".into()), Some("new.ARW".into()), Some("moved.ARW".into()), None]);
        let live = over[3].live();
        assert_eq!((live.record.done(), live.record.failed(), live.record.rest.len()), (1, 1, 1));
        assert!(over[1].live().record.lines[0].files[1].sum.is_some());
        drop(live);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_job_waits_for_marks_and_can_be_stopped_and_paused() {
        let dir = folder("stop");
        let mut tasks = Tasks::start(egui::Context::default());
        tasks.set_unsaved([dir.join("from/a.ARW")].into());
        let items = ["a.ARW", "b.ARW", "c.ARW"].map(|n| Item { to: vec![dir.join("to").join(n)], ..item(&dir, n) });
        let job = tasks.add(Order { op: Op::Copy, items: items.into(), ..Order::default() });
        assert_eq!(tasks.reserved().len(), 5);
        thread::sleep(Duration::from_millis(80));
        assert!(names(&dir.join("to")).is_empty());
        job.pause(true);
        tasks.set_unsaved(HashSet::new());
        thread::sleep(Duration::from_millis(80));
        assert!(names(&dir.join("to")).len() < 5);
        job.stop();
        let (_, over) = wait(&tasks);
        let record = &over[0].live().record;
        assert!(record.done() < 3 && record.rest.len() == 3 - record.done(), "{:?}", record.lines);
        assert!(names(&dir.join("to")).iter().all(|n| !n.contains("tmp")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parts_of_photos_are_deleted() {
        let dir = folder("parts");
        let mut tasks = Tasks::start(egui::Context::default());
        let order = |part| {
            let items = vec![Item { part, ..item(&dir, "a.ARW") }];
            Order { op: Op::Delete, for_good: true, items, ..Order::default() }
        };
        let jpeg = order(Part::Raw);
        tasks.add(jpeg);
        let (changes, _) = wait(&tasks);
        assert_eq!(names(&dir.join("from")), ["a.JPG", "b.ARW", "c.ARW"]);
        assert_eq!(changes[0].files.as_ref().unwrap().main, dir.join("from/a.JPG"));
        fs::write(dir.join("from/a.ARW"), "raw").unwrap();
        tasks.add(order(Part::Jpeg));
        wait(&tasks);
        assert_eq!(names(&dir.join("from")), ["a.ARW", "b.ARW", "c.ARW"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_folders_have_in_common() {
        let of = |list: &[&str]| common(list.iter().map(PathBuf::from));
        assert_eq!(of(&["/p/DCIM/100", "/p/DCIM/101"]), [PathBuf::from("/p/DCIM")]);
        assert_eq!(of(&["/p/DCIM/100"]), [PathBuf::from("/p/DCIM/100")]);
    }
}
