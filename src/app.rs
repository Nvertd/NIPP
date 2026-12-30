//! The app: which page is open, opening folders, saving marks, deleting, and
//! the bar at the top. The pages themselves are in `home`, `page` and others.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{
    Align2, Context, Event, Id, Key, Popup, PopupCloseBehavior, RectAlign, Response, RichText, Ui, ViewportCommand,
    vec2,
};

use crate::cull::{Change, Cull};
use crate::convert::Convert;
use crate::copies::Copies;
use crate::dialogs::Dialog;
use crate::file_page::FilePage;
use crate::files::{Done, Job, Worker};
use crate::home::Home;
use crate::icons::Icon;
use crate::jobs::Jobs;
use crate::keys::{self, Action, Combo, Taps};
use crate::loader::Loader;
use crate::log;
use crate::marks::{Flag, Tag};
use crate::more::{Spot, Visit};
use crate::operations::Operations;
use crate::page::CullPage;
use crate::photo::Scan;
use crate::places::{self, Place, Watcher};
use crate::preferences::Preferences;
use crate::settings::Settings;
use crate::slow::Slow;
use crate::theme::{self, palette};
use crate::{changelog, facts, system};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Home,
    Photos,
    /// File Operations, and Export.
    Files,
    /// UV/IR Convert.
    Convert,
}

/// Popups that open on a button.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pop {
    Summary,
    Grouping,
    Advance,
    Sort,
    Magnify,
    FilterList,
    Rules,
    SendTo,
    Sources,
    Slow,
    NamePresets,
}

/// What waits until all marks are saved.
#[derive(Clone, PartialEq)]
enum Leaving {
    Close,
    Open(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Quit {
    No,
    WhenDone,
    Stopping,
}

/// What the home page says about the folders.
#[derive(Clone, Copy, PartialEq)]
pub enum Folder {
    None,
    Scanning,
    Open,
}

/// How long marks wait before they are saved, in case more follow.
const SAVE_AFTER: Duration = Duration::from_millis(400);

pub struct App {
    pub settings: Settings,
    saved_settings: Settings,
    settings_changed: Option<Instant>,

    pub page: Page,
    pub folder: Folder,
    pub places: Vec<Arc<Place>>,
    /// What stands in the boxes for the folders, and which one is wrong.
    pub lines: Vec<String>,
    pub bad_line: Option<usize>,
    pub watcher: Watcher,
    looked: Option<Instant>,
    /// Whether to go on to the Photos page once the folders are read.
    then_photos: bool,
    /// What was last noted about the open folders.
    remembered: Option<(u64, bool)>,
    pub clocks_changed: Option<Instant>,
    pub scan: Option<Scan>,
    pub skipped: usize,
    picker: Option<(Option<usize>, Receiver<Option<PathBuf>>)>,

    pub cull: Cull,
    pub loader: Loader,
    pub home: Home,
    pub cull_page: CullPage,
    pub slow: Slow,

    pub pop: Option<Pop>,
    pub dialog: Option<Dialog>,
    pub preferences: Preferences,
    pub operations: Operations,
    taps: Taps,
    toast: Option<(String, Instant)>,

    worker: Worker,
    /// Photos with marks to save, and when they were last changed.
    pub unsaved: HashMap<usize, Instant>,
    pub saving: HashSet<usize>,
    pub jobs: Jobs,
    pub copies: Copies,
    pub file_page: FilePage,
    pub convert: Convert,
    /// Grows when photos get other numbers or files.
    pub stamp: u64,
    leaving: Option<Leaving>,
    /// Whether to close once the jobs are done, or stopped.
    pub quit: Quit,
    /// How much room the buttons on the Photos page take in the top bar.
    send_width: f32,
    may_close: bool,
}

impl App {
    pub fn new(ctx: &Context, mut settings: Settings) -> App {
        theme::install(ctx);
        system::catch_quit(ctx);
        theme::set_light(ctx, settings.light);
        let own: Vec<_> = settings.name_formats.iter().map(|f| (f.name.clone(), f.pieces.clone())).collect();
        settings.more.start_presets(&own);
        App {
            saved_settings: settings.clone(),
            settings_changed: None,
            page: Page::Home,
            folder: Folder::None,
            places: Vec::new(),
            lines: Vec::new(),
            bad_line: None,
            watcher: Watcher::start(ctx.clone()),
            looked: None,
            then_photos: false,
            remembered: None,
            clocks_changed: None,
            scan: None,
            skipped: 0,
            picker: None,
            cull: Cull::default(),
            loader: Loader::new(ctx.clone()),
            home: Home::default(),
            cull_page: CullPage::default(),
            slow: Slow::default(),
            pop: None,
            dialog: None,
            preferences: Preferences::default(),
            operations: Operations::default(),
            taps: Taps::default(),
            toast: None,
            worker: Worker::start(ctx.clone()),
            unsaved: HashMap::new(),
            saving: HashSet::new(),
            jobs: Jobs::new(ctx),
            copies: Copies::load(ctx),
            file_page: FilePage::default(),
            convert: Convert::new(ctx),
            stamp: 0,
            leaving: None,
            quit: Quit::No,
            send_width: 210.0,
            may_close: false,
            settings,
        }
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    // ---- folders

    /// Opens these folders together, in place of those that are open.
    pub fn open_folders(&mut self, paths: Vec<PathBuf>) {
        let mut open: Vec<PathBuf> = Vec::new();
        for path in paths {
            if !open.contains(&path) {
                open.push(path);
            }
        }
        if self.settings.subfolders {
            // what is inside another one is there already
            let all = open.clone();
            open.retain(|path| {
                let outer = all.iter().find(|other| *other != path && path.starts_with(other));
                if let Some(outer) = outer {
                    self.toast(format!("{} is part of {}", places::folder_name(path), outer.display()));
                }
                outer.is_none()
            });
        }
        self.page = Page::Home;
        self.pop = None;
        self.then_photos = false;
        self.bad_line = None;
        self.lines = open.iter().map(|p| p.display().to_string()).collect();
        self.folder = if open.is_empty() { Folder::None } else { Folder::Scanning };
        self.leaving = Some(Leaving::Open(open));
        self.scan = None;
    }

    /// The folders that are open, or about to be.
    pub fn open_paths(&self) -> Vec<PathBuf> {
        if let Some(Leaving::Open(paths)) = &self.leaving {
            return paths.clone();
        }
        self.places.iter().map(|p| p.path.clone()).collect()
    }

    /// Changes one of the open folders, or adds one after the last.
    pub fn set_folder(&mut self, line: usize, path: PathBuf) {
        let mut paths = self.open_paths();
        if !path.is_dir() {
            log::write(&format!("no such folder: {}", path.display()));
            self.bad_line = Some(line);
            return;
        }
        match paths.get_mut(line) {
            Some(old) if *old == path => return self.bad_line = None,
            Some(old) => *old = path,
            None => paths.push(path),
        }
        self.open_folders(paths);
    }

    pub fn close_folder(&mut self, line: usize) {
        let mut paths = self.open_paths();
        if line < paths.len() {
            paths.remove(line);
        }
        self.open_folders(paths);
    }

    /// Goes on where a visit left off.
    pub fn open_visit(&mut self, visit: &Visit) {
        let ids: Vec<String> = self.places.iter().map(|p| p.id.clone()).collect();
        if self.folder == Folder::Open && !self.cull.is_empty() && visit.is_of(&ids) {
            return self.to_photos();
        }
        self.open_folders(visit.spots.iter().map(|s| self.watcher.find(&s.id, &s.path)).collect());
        self.then_photos = true;
    }

    fn start_scan(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        self.places = self.watcher.places(&paths);
        self.settings.more.folders = paths.clone();
        self.cull = Cull::default();
        self.skipped = 0;
        self.file_page = FilePage::default();
        self.convert = Convert::new(ctx);
        self.stamp += 1;
        self.loader = Loader::new(ctx.clone());
        self.home = Home::default();
        self.cull_page.reset();
        self.clocks_changed = None;
        let Some(first) = paths.first() else { return };
        self.settings.folder = first.clone();
        for place in &self.places {
            let subfolders = self.settings.subfolders;
            log::write(&format!("open {} (subfolders: {subfolders}, {:?})", place.path.display(), place.kind));
        }
        let clocks = self.clocks();
        self.scan = Some(Scan::start(self.places.clone(), clocks, self.settings.subfolders, ctx.clone()));
    }

    pub fn scan_progress(&self) -> Option<(usize, usize)> {
        self.scan.as_ref().map(|s| (s.read, s.photos.len()))
    }

    fn finish_scan(&mut self, ctx: &Context) {
        let Some(contents) = self.scan.as_mut().and_then(Scan::update) else { return };
        self.scan = None;
        // the photos get new numbers, now that all their times are known
        self.loader = Loader::new(ctx.clone());
        self.folder = Folder::Open;
        self.skipped = contents.skipped;
        self.cull = Cull::new(contents.photos, &self.settings);
        self.stamp += 1;
        self.copies.look_again();
        let found = facts::grouping(&self.cull.grouping, self.settings.groups.groups);
        log::write(&format!("grouping: {found}"));

        // as these folders were left the last time
        let ids: Vec<String> = self.places.iter().map(|p| p.id.clone()).collect();
        if let Some(visit) = self.settings.more.visit(&ids).cloned() {
            self.cull.filters = visit.filters;
            self.cull.arrange(&self.settings);
            self.cull_page.photo_view = visit.photo_view;
            let name = |path: &Path| path.file_name().map(|n| n.to_owned());
            let photos = &self.cull.photos;
            let left = visit.photo.as_ref();
            let at = left.and_then(|left| {
                let same = photos.iter().position(|p| p.files.main == *left);
                // the letter of a card can change
                same.or_else(|| photos.iter().position(|p| name(&p.files.main) == name(left)))
            });
            self.cull.current = at;
        }
        self.cull.settle(self.cull_page.photo_view);
        if std::mem::take(&mut self.then_photos) && !self.cull.is_empty() {
            self.to_photos();
        }
    }

    /// Opens the Photos page, and puts the folders first under Recent.
    pub fn to_photos(&mut self) {
        self.page = Page::Photos;
        self.pop = None;
        let spot = |p: &Arc<Place>| Spot { path: p.path.clone(), id: p.id.clone(), name: p.name.clone(), kind: p.kind };
        self.settings.more.remember(Visit {
            spots: self.places.iter().map(spot).collect(),
            when: system::now(),
            ..Visit::default()
        });
        self.remembered = None;
        self.remember_visit();
    }

    /// Notes how the open folders look now, to come back to that.
    fn remember_visit(&mut self) {
        let now = Some((self.cull.version, self.cull_page.photo_view));
        if self.folder != Folder::Open || self.remembered == now || self.cull.photos.is_empty() {
            return;
        }
        self.remembered = now;
        let ids: Vec<String> = self.places.iter().map(|p| p.id.clone()).collect();
        let Some(visit) = self.settings.more.visits.iter_mut().find(|v| v.is_of(&ids)) else { return };
        visit.photos = self.cull.count();
        if visit.filters != self.cull.filters {
            visit.filters = self.cull.filters.clone();
        }
        visit.photo = self.cull.current.map(|c| self.cull.photos[c].files.main.clone());
        visit.photo_view = self.cull_page.photo_view;
    }

    /// Asks for a folder, to put it at `line`, or in place of all.
    pub fn browse(&mut self, line: Option<usize>, frame: &eframe::Frame, ctx: &Context) {
        if self.picker.is_some() {
            return;
        }
        let mut dialog = rfd::AsyncFileDialog::new().set_title("Open a folder").set_parent(frame);
        let near = line.and_then(|i| self.places.get(i)).or(self.places.first()).map(|p| p.path.clone());
        if let Some(near) = near.or(Some(self.settings.folder.clone())).filter(|f| f.is_dir()) {
            dialog = dialog.set_directory(near);
        }
        let picked = dialog.pick_folder();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let folder = pollster::block_on(picked).map(|f| f.path().to_owned());
            let _ = tx.send(folder);
            ctx.request_repaint();
        });
        self.picker = Some((line, rx));
    }

    fn take_picked_folder(&mut self, ctx: &Context) {
        match self.picker.as_ref().map(|(line, picked)| (*line, picked.try_recv())) {
            Some((line, Ok(folder))) => {
                self.picker = None;
                match (line, folder) {
                    (_, None) => {}
                    (Some(line), Some(folder)) => self.set_folder(line, folder),
                    (None, Some(folder)) => self.open_folders(vec![folder]),
                }
            }
            Some((_, Err(TryRecvError::Disconnected))) => {
                log::write("ERROR the folder dialog failed");
                self.picker = None;
            }
            _ => {}
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        let folder =
            |path: &PathBuf| if path.is_dir() { Some(path.clone()) } else { path.parent().map(Path::to_owned) };
        let folders: Vec<PathBuf> = dropped.iter().filter_map(folder).collect();
        if !folders.is_empty() {
            self.open_folders(folders);
        }
    }

    /// Notices cards that come and go.
    fn look_at_drives(&mut self, ctx: &Context) {
        const EVERY: Duration = Duration::from_secs(1);
        if !self.watcher.has_looked() {
            return;
        }
        let rest = self.looked.map_or(Duration::ZERO, |at| EVERY.saturating_sub(at.elapsed()));
        if !rest.is_zero() || self.leaving.is_some() {
            ctx.request_repaint_after(rest.max(Duration::from_millis(20)));
            return;
        }
        let is_first = self.looked.is_none();
        self.looked = Some(Instant::now());
        ctx.request_repaint_after(EVERY);
        if is_first {
            self.start_with_folders();
            return;
        }
        let gone: Vec<PathBuf> = self.open_paths().into_iter().filter(|p| self.watcher.is_gone(p)).collect();
        // a job goes on when the card is back, and so do its photos
        if self.jobs.tasks.running().is_some_and(|j| j.live().lost.is_some()) {
            return;
        }
        if let Some(first) = gone.first() {
            let place = self.places.iter().find(|p| p.path == *first).map(|p| p.name.clone());
            let name = system::letter(first).map(|letter| format!("{letter}:")).or(place).unwrap_or_default();
            log::write(&format!("taken out: {}", first.display()));
            let rest = self.open_paths().into_iter().filter(|p| !gone.contains(p)).collect();
            self.open_folders(rest);
            self.toast(format!("{name} was taken out"));
        }
    }

    /// Opens what was open the last time, or else the only card there is.
    fn start_with_folders(&mut self) {
        let last = &self.settings.more.folders;
        let is_new = last.is_empty() && self.settings.more.visits.is_empty();
        let last = if is_new { vec![self.settings.folder.clone()] } else { last.clone() };
        let (here, missing): (Vec<_>, Vec<_>) = last.into_iter().partition(|p| p.is_dir());
        for path in missing {
            log::write(&format!("the folder is not there: {}", path.display()));
        }
        if !here.is_empty() {
            return self.open_folders(here);
        }
        let cards: Vec<_> = self.watcher.drives().into_iter().filter(|d| d.kind == places::Kind::Card).collect();
        if let [card] = &cards[..] {
            self.open_folders(vec![card.folder.clone()]);
        }
    }

    // ---- clocks

    /// The seconds to add to the times of each open folder.
    pub fn clocks(&self) -> Vec<i64> {
        self.places.iter().map(|p| self.settings.more.clocks.get(&p.id).copied().unwrap_or(0)).collect()
    }

    pub fn set_clock(&mut self, place: usize, seconds: i64) {
        let id = self.places[place].id.clone();
        if seconds == 0 {
            self.settings.more.clocks.remove(&id);
        } else {
            self.settings.more.clocks.insert(id, seconds);
        }
        self.clocks_changed = Some(Instant::now());
    }

    /// Sorts the photos again, once the numbers stand still.
    fn apply_clocks(&mut self, ctx: &Context) {
        const WAIT: Duration = Duration::from_millis(500);
        let Some(since) = self.clocks_changed else { return };
        if since.elapsed() < WAIT {
            return ctx.request_repaint_after(WAIT);
        }
        // what is being saved goes by the old numbers
        if self.scan.is_some() || !self.unsaved.is_empty() || self.worker.is_busy() || self.jobs.tasks.is_busy() {
            return ctx.request_repaint_after(WAIT);
        }
        self.clocks_changed = None;
        let clocks = self.clocks();
        log::write(&format!("clocks: {clocks:?} s"));
        let new = self.cull.set_clocks(&clocks, &self.settings);
        self.saving.clear();
        self.loader = Loader::new(ctx.clone());
        self.stamp += 1;
        self.file_page.renumber(&new);
        self.convert.renumber(&new);
        self.operations.refresh();
    }

    // ---- marks

    /// Marks the selected photos.
    pub fn mark(&mut self, change: &Change) {
        let targets = self.cull.targets();
        let held: HashSet<usize> = targets.iter().copied().filter(|i| self.jobs.is_held(*i)).collect();
        if let Some(op) = self.jobs.tasks.running().map(|j| j.op).filter(|_| !held.is_empty()) {
            let being = op.done().to_lowercase();
            let n = held.len();
            let first = held.iter().next().map(|i| self.cull.photos[*i].name.clone()).unwrap_or_default();
            let text = match (n, n == targets.len()) {
                (1, true) => format!("{first} is being {being}. Mark it when that is done."),
                (_, true) => format!("These photos are being {being}. Mark them when that is done."),
                (1, _) => format!("1 photo is still being {being} and was not marked"),
                _ => format!("{} are still being {being} and were not marked", facts::count(n, "photo")),
            };
            self.toast(text);
            if n == targets.len() {
                return;
            }
        }
        let in_photo_view = self.cull_page.photo_view;
        for photo in self.cull.change(change, &self.settings, in_photo_view, &held) {
            self.unsaved.insert(photo, Instant::now());
        }
    }

    /// Gives the selected photos a tag, or takes it away if all have it.
    pub fn toggle_tag(&mut self, tag: Tag) {
        let all = self.cull.targets().iter().all(|i| self.cull.photos[*i].marks.tag == Some(tag));
        self.mark(&Change::Tag((!all).then_some(tag)));
    }

    pub fn add_keywords(&mut self, text: &str) {
        let words: Vec<String> =
            text.split([',', ';']).map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect();
        if !words.is_empty() {
            self.mark(&Change::AddKeywords(words));
        }
    }

    /// Photos whose marks could not be saved, and why.
    pub fn save_problems(&self) -> (usize, Option<&str>) {
        let mut problems = self.cull.photos.iter().filter_map(|p| p.not_saved.as_deref());
        let first = problems.next();
        (first.map_or(0, |_| 1 + problems.count()), first)
    }

    pub fn save_again(&mut self) {
        for (i, photo) in self.cull.photos.iter_mut().enumerate() {
            if photo.not_saved.take().is_some() {
                self.unsaved.insert(i, Instant::now() - SAVE_AFTER);
            }
        }
    }

    fn send_marks(&mut self, ctx: &Context) {
        let now = Instant::now();
        let due: Vec<usize> = self
            .unsaved
            .iter()
            .filter(|(i, since)| {
                // one after the other, so each starts from what the last one saved
                // and only when it is known where the file is
                !self.saving.contains(i)
                    && !self.jobs.is_moving(**i)
                    && (self.leaving.is_some() || now - **since >= SAVE_AFTER)
            })
            .map(|(i, _)| *i)
            .collect();
        for i in due {
            self.unsaved.remove(&i);
            let photo = &mut self.cull.photos[i];
            photo.not_saved = None;
            if photo.marks != photo.saved && !self.cull.is_gone(i) {
                let photo = &self.cull.photos[i];
                let (from, to) = (photo.saved.clone(), photo.marks.clone());
                self.worker.send(Job { id: i, files: photo.files.clone(), from, to });
                self.saving.insert(i);
            }
        }
        if !self.unsaved.is_empty() {
            ctx.request_repaint_after(SAVE_AFTER);
        }
    }

    fn take_results(&mut self) {
        for Done { id, main, result } in self.worker.poll() {
            self.saving.remove(&id);
            // it may be a photo of the folder before
            let Some(photo) = self.cull.photos.get_mut(id).filter(|p| p.files.main == main) else { continue };
            match result {
                Ok(marks) => {
                    photo.saved = marks;
                    self.operations.refresh(); // there may be a new .xmp file
                    self.file_page.refresh();
                }
                Err(why) => photo.not_saved = Some(why),
            }
        }
    }

    // ---- leaving

    fn leave(&mut self, ctx: &Context) {
        if system::quit_asked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let close_asked = ctx.input(|i| i.viewport().close_requested());
        let (failed, _) = self.save_problems();
        let busy = !self.unsaved.is_empty() || self.worker.is_busy();
        if close_asked && !self.may_close && self.jobs.tasks.is_busy() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.quit == Quit::No {
                self.dialog = Some(Dialog::Quit);
            }
            return;
        }
        if self.quit != Quit::No {
            if self.jobs.tasks.is_busy() {
                return;
            }
            self.quit = Quit::No;
            self.leaving = Some(Leaving::Close);
        }
        if close_asked && !self.may_close && (busy || failed > 0) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.leaving = Some(Leaving::Close);
        }
        if busy || self.leaving.is_none() || self.dialog == Some(Dialog::NotSaved) {
            return;
        }
        if failed > 0 {
            self.dialog = Some(Dialog::NotSaved);
            return;
        }
        self.finish_leaving(ctx);
    }

    /// Goes on even if some marks were not saved.
    pub fn finish_leaving(&mut self, ctx: &Context) {
        match self.leaving.take() {
            Some(Leaving::Close) => {
                self.may_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Some(Leaving::Open(paths)) => self.start_scan(ctx, paths),
            None => {}
        }
    }

    pub fn stay(&mut self) {
        if matches!(self.leaving, Some(Leaving::Open(_))) {
            self.folder = Folder::Open;
            self.lines = self.places.iter().map(|p| p.path.display().to_string()).collect();
            self.then_photos = false;
        }
        self.leaving = None;
    }

    // ---- pages

    pub fn go_home(&mut self) {
        self.page = Page::Home;
        self.cull_page.zoom = None;
        self.pop = None;
    }

    /// Shows a popup at `button`, which opens and closes it.
    pub fn popup(
        &mut self,
        which: Pop,
        button: &Response,
        align: RectAlign,
        width: f32,
        content: impl FnOnce(&mut App, &mut Ui),
    ) {
        if button.clicked() {
            self.pop = if self.pop == Some(which) { None } else { Some(which) };
        }
        if self.pop != Some(which) {
            return;
        }
        let ctx = button.ctx.clone();
        // a list that is open in the popup takes the next click or Escape
        let list_open = Popup::is_any_open(&ctx);
        let margin = if matches!(which, Pop::Sort | Pop::Magnify | Pop::SendTo) { 7 } else { 13 };
        let shown = Popup::from_response(button)
            .open(true)
            .close_behavior(PopupCloseBehavior::IgnoreClicks)
            .align(align)
            .align_alternatives(&[RectAlign::TOP_START, RectAlign::TOP_END, RectAlign::BOTTOM_END])
            .gap(6.0)
            .width(width)
            .frame(theme::popup_frame(&ctx, margin))
            .show(|ui| {
                ui.set_width(width - 2.0 * margin as f32);
                content(self, ui);
            });
        let Some(shown) = shown else { return };
        let outside = ctx.input(|i| {
            let pressed = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten();
            pressed.is_some_and(|at| !shown.response.rect.contains(at) && !button.rect.contains(at))
        });
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if !list_open && (outside || escape) {
            self.pop = None;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let rect = ui.max_rect();
        let bar = egui::Rect::from_min_size(rect.min + vec2(12.0, 8.0), vec2(rect.width() - 24.0, 42.0));
        let at_home = self.page == Page::Home;

        let (mut right_edge, mut bar_edge) = (bar.right(), 0.0);
        theme::area(ui, bar, theme::row_layout_right(), |ui| {
            if theme::icon_button(ui, Icon::Sun, "Light or dark").clicked() {
                self.settings.light = !self.settings.light;
                theme::set_light(ui.ctx(), self.settings.light);
            }
            if theme::icon_button(ui, Icon::Help, &self.settings.keys.tip("Shortcuts", Action::Shortcuts)).clicked() {
                self.dialog = Some(Dialog::Shortcuts);
            }
            if theme::icon_button(ui, Icon::Settings, "Settings").clicked() {
                self.dialog = Some(Dialog::Settings);
            }
            self.jobs_button(ui);
            right_edge = ui.min_rect().left();
            if self.page == Page::Photos && !self.cull.is_empty() {
                ui.add_space(18.0);
                self.send_buttons(ui);
                self.send_width = right_edge - ui.min_rect().left();
                right_edge = ui.min_rect().left();
            } else if self.page != Page::Photos {
                // the progress stays in the same place on all pages
                bar_edge -= self.send_width;
            }
            bar_edge += right_edge;
        });
        let room = egui::Rect::from_min_max(egui::pos2(bar.left() + 430.0, bar.top()), egui::pos2(bar_edge - 12.0, bar.bottom()));
        if let Some(edge) = self.show_progress_bar(ui, room) {
            right_edge = edge;
        }
        if at_home {
            return;
        }
        let left = bar.with_max_x(right_edge - 12.0);
        theme::area(ui, left, theme::row_layout(), |ui| {
            if theme::icon_button(ui, Icon::Home, &self.settings.keys.tip("Home", Action::Home)).clicked() {
                self.go_home();
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(1.0);
                ui.label(RichText::new("NIPP").font(theme::heavy(20.0))).on_hover_text("Nvertd Image Pre-Processing");
                self.version_button(ui, false);
            });
            let (line, _) = ui.allocate_exact_size(vec2(9.0, 28.0), egui::Sense::hover());
            ui.painter().vline(line.center().x, line.y_range(), egui::Stroke::new(1.0, p.line));
            if matches!(self.page, Page::Files | Page::Convert) {
                return self.files_title(ui);
            }
            ui.label(RichText::new("Photos").font(theme::heavy(18.0)));
            let folders: Vec<String> = self.places.iter().map(|p| p.path.display().to_string()).collect();
            // leaves room for the button that says why photos load slowly
            let pill = if self.loader.is_slow() || self.pop == Some(Pop::Slow) { 210.0 } else { 0.0 };
            let width = (ui.available_width() - pill).max(40.0);
            let text = theme::fit_text(ui.painter(), &folders.join(" + "), theme::regular(14.0), p.muted, width);
            ui.label(text).on_hover_text(folders.join("\n"));
            self.slow_button(ui);
        });
    }

    /// The version, which opens the change log.
    pub fn version_button(&mut self, ui: &mut Ui, long: bool) {
        let p = palette(ui.ctx());
        let stage = if changelog::STAGE.is_empty() { String::new() } else { format!(" {}", changelog::STAGE) };
        let text = format!("{}{}{stage}", if long { "Version " } else { "" }, changelog::VERSION);
        let (size, icon) = if long { (13.0, 16.0) } else { (12.0, 13.0) };
        let galley = theme::layout_text(ui, text, theme::regular(size));
        let area = vec2(galley.size().x + 8.0 + icon, galley.size().y.max(icon));
        let (rect, response) = ui.allocate_exact_size(area, egui::Sense::click());
        let color = if response.hovered() { p.text } else { p.muted };
        let at = egui::Rect::from_center_size(rect.right_center() - vec2(icon / 2.0, 0.0), vec2(icon, icon));
        Icon::History.paint(ui.painter(), at, color);
        ui.painter().galley(rect.left_center() - vec2(0.0, galley.size().y / 2.0), galley, color);
        theme::focus_ring(ui, &response, rect, 4);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Change log"));
        if response.on_hover_text("Change log").clicked() {
            self.dialog = Some(Dialog::ChangeLog);
        }
    }

    fn show_toast(&mut self, ctx: &Context) {
        const TIME: Duration = Duration::from_millis(2600);
        let Some((text, since)) = &self.toast else { return };
        let age = since.elapsed();
        if age >= TIME {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(TIME - age);
        let p = palette(ctx);
        egui::Area::new(Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -140.0))
            .show(ctx, |ui| {
                egui::Frame::new().fill(p.primary).corner_radius(10).inner_margin(egui::Margin::symmetric(16, 9)).show(
                    ui,
                    |ui| {
                        let text = RichText::new(text).font(theme::bold(14.0)).color(p.on_primary);
                        // the area remembers the width of the notice before
                        ui.add(egui::Label::new(text).extend())
                    },
                );
            });
    }

    // ---- keyboard

    fn keys(&mut self, frame: &eframe::Frame, ctx: &Context) {
        if self.dialog.is_some() || self.jobs.window.is_open() || self.cull_page.is_boxing() {
            self.taps = Taps::default();
            return;
        }
        let is_typing = ctx.text_edit_focused();
        // a button reached with Tab gets the keys itself
        let on_button = ctx.memory(|m| m.focused().is_some());
        let popup_open = self.pop.is_some() || Popup::is_any_open(ctx);
        for event in ctx.input(|i| i.events.clone()) {
            if let Some(key) = self.taps.next(&event)
                && !is_typing
                && let Some(action) = self.settings.keys.find(Combo::tapped(key))
            {
                self.do_action(action, frame, ctx);
                continue;
            }
            let Event::Key { key, pressed: true, repeat, modifiers, .. } = event else { continue };
            if keys::is_held_with_others(key) {
                continue;
            }
            let button_key = matches!(key, Key::Enter | Key::Space | Key::Tab) || keys::is_arrow(key);
            if (on_button && button_key) || (popup_open && key == Key::Escape) {
                continue;
            }
            let combo = Combo::pressed(key, modifiers);
            if cfg!(target_os = "macos") && key == Key::W && modifiers.command {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                continue;
            }
            if is_typing && !combo.ctrl {
                continue;
            }
            match self.settings.keys.find(combo) {
                _ if key == Key::Escape => self.step_back(),
                Some(Action::Browse) if !repeat => self.do_action(Action::Browse, frame, ctx),
                Some(action) if !is_typing && (!repeat || action.repeats()) => self.do_action(action, frame, ctx),
                _ => {}
            }
        }
    }

    fn do_action(&mut self, action: Action, frame: &eframe::Frame, ctx: &Context) {
        match action {
            Action::Browse => {
                self.go_home();
                self.browse(None, frame, ctx);
            }
            action => self.act(action, ctx),
        }
    }

    fn step_back(&mut self) {
        match self.page {
            Page::Home => {}
            Page::Photos if self.cull_page.data.step_back() => {}
            Page::Photos if self.cull_page.zoom.is_some() => self.cull_page.zoom = None,
            Page::Photos if self.cull.selected.len() > 1 => self.cull.deselect(true),
            Page::Photos => self.set_photo_view(false),
            Page::Files => self.leave_files(),
            Page::Convert if self.convert.step_back() => {}
            Page::Convert => self.leave_files(),
        }
    }

    fn act(&mut self, action: Action, ctx: &Context) {
        match action {
            Action::Shortcuts => return self.dialog = Some(Dialog::Shortcuts),
            Action::Home if self.page != Page::Home => return self.go_home(),
            Action::Next if self.page == Page::Convert => return self.convert.step(&self.file_page.sent, 1),
            Action::Previous if self.page == Page::Convert => return self.convert.step(&self.file_page.sent, -1),
            Action::Magnify if self.page == Page::Convert => {
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                return self.convert.toggle_zoom(&self.settings, pointer);
            }
            _ if self.page != Page::Photos || self.cull.is_empty() => return,
            _ => {}
        }
        let grid = !self.cull_page.photo_view;
        let within_group = !grid && self.settings.grouping && !self.settings.arrows_change_group;
        match action {
            Action::Next => self.cull.step(1, within_group),
            Action::Previous => self.cull.step(-1, within_group),
            Action::Down if grid => self.cull_page.move_rows(&mut self.cull, 1),
            Action::Up if grid => self.cull_page.move_rows(&mut self.cull, -1),
            Action::Down => self.cull.step_group(1),
            Action::Up => self.cull.step_group(-1),
            Action::PageDown if grid => self.cull_page.move_pages(&mut self.cull, 1),
            Action::PageUp if grid => self.cull_page.move_pages(&mut self.cull, -1),
            Action::PageDown | Action::PageUp => {}
            Action::First => self.cull.step(isize::MIN / 2, false),
            Action::Last => self.cull.step(isize::MAX / 2, false),
            Action::SelectAll => self.select_all(),
            Action::Keep => self.mark(&Change::Flag(Some(Flag::Keep))),
            Action::Reject => self.mark(&Change::Flag(Some(Flag::Reject))),
            Action::Reset => self.mark(&Change::Flag(None)),
            Action::Stars(n) => self.mark(&Change::Stars(n)),
            Action::Color(tag) => self.toggle_tag(tag),
            Action::Advance => self.toggle_advance(),
            Action::PhotoOrGrid => self.set_photo_view(grid),
            Action::Grid => self.set_photo_view(false),
            Action::Magnify => {
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                self.cull_page.toggle_zoom(&self.settings, pointer);
            }
            Action::Grouping => self.toggle_grouping(),
            Action::Filters => self.settings.show_filters = !self.settings.show_filters,
            Action::Data => self.cull_page.data.toggle(),
            Action::MarkingBar => self.settings.more.marking_bar = !self.settings.more.marking_bar,
            Action::SendTo => self.pop = if self.pop == Some(Pop::SendTo) { None } else { Some(Pop::SendTo) },
            Action::Home | Action::Browse | Action::Shortcuts => {}
        }
    }

    pub fn set_photo_view(&mut self, photo_view: bool) {
        self.cull_page.photo_view = photo_view;
        self.cull_page.zoom = None;
        // the photo view always has a photo selected
        if photo_view && self.cull.selected.is_empty() {
            self.cull.deselect(true);
        }
    }

    pub fn toggle_grouping(&mut self) {
        self.settings.grouping = !self.settings.grouping;
        self.cull.arrange(&self.settings);
    }

    pub fn toggle_advance(&mut self) {
        let on = !self.settings.advance.on;
        self.settings.advance.on = on;
        self.toast(format!("Next after marking: {}", if on { "on" } else { "off" }));
    }

    fn remember_settings(&mut self, ctx: &Context) {
        ctx.input(|i| {
            let window = i.viewport();
            self.settings.maximized = window.maximized.unwrap_or(false);
            if !self.settings.maximized && window.minimized != Some(true) && window.fullscreen != Some(true) {
                self.settings.window = window.inner_rect.map(|r| [r.width().round(), r.height().round()]);
            }
        });
        if self.settings == self.saved_settings {
            self.settings_changed = None;
        } else if self.settings_changed.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(1) {
            self.save_settings();
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn save_settings(&mut self) {
        if self.settings != self.saved_settings {
            self.settings.save();
            self.saved_settings = self.settings.clone();
        }
        self.settings_changed = None;
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.take_results();
        self.take_jobs(&ctx);
        if let Some(found) = self.copies.update() {
            let text = match found {
                0 => "No copies found there".to_owned(),
                n => format!("Found copies of {}", facts::count(n, "photo")),
            };
            self.toast(text);
        }
        self.finish_scan(&ctx);
        self.take_picked_folder(&ctx);
        self.look_at_drives(&ctx);
        self.apply_clocks(&ctx);
        self.remember_visit();
        self.keys(frame, &ctx);
        self.loader.begin_frame();

        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, 0, palette(&ctx).background);
        self.top_bar(ui);
        let below = egui::Rect::from_min_max(screen.min + vec2(12.0, 58.0), screen.max - vec2(12.0, 12.0));
        match self.page {
            Page::Home => self.show_home(ui, below, frame),
            Page::Photos => self.show_photos(ui, below),
            Page::Files => self.show_files(ui, below),
            Page::Convert => self.show_convert(ui, below),
        }
        self.show_progress(&ctx);
        self.show_dialog(&ctx);
        self.show_toast(&ctx);
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let stroke = egui::Stroke::new(3.0, palette(&ctx).accent);
            ui.painter().rect_stroke(screen.shrink(8.0), 14, stroke, egui::StrokeKind::Inside);
        }

        // photos that are deleted or renamed can't be read just now
        self.loader.is_paused = self.jobs.is_changing_files();
        self.loader.end_frame();
        self.send_marks(&ctx);
        self.tell_unsaved();
        self.leave(&ctx);
        self.remember_settings(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
        log::write("closed");
    }
}
