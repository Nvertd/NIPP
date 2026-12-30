//! The jobs of the app: starting them, taking over what they changed, and
//! what stays closed while they run. The work itself is done in `tasks`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::App;
use crate::facts::count;
use crate::history::History;
use crate::log;
use crate::photo::{self, Photo};
use crate::progress::Progress;
use crate::tasks::{Change, Item, Job, Op, Order, Part, State, Tasks};

pub struct Jobs {
    pub tasks: Tasks,
    pub history: History,
    pub window: Progress,
    /// What came of the last job of each kind, for its page.
    pub results: HashMap<Op, Arc<Job>>,
    /// Jobs that no longer lock the page they came from.
    pub freed: HashSet<u64>,
    changes: Vec<Change>,
    applied: Instant,
    ids: HashMap<PathBuf, usize>,
    ids_for: Option<u64>,
    /// Photos the running job still has to do with. They can't be marked.
    held: HashSet<usize>,
    /// Those of them whose files may be somewhere else already.
    moving: HashSet<usize>,
    /// Photos that jobs will delete or take away.
    leaving: HashSet<usize>,
    looked: Vec<(u64, u64)>,
    looked_for: Option<u64>,
}

impl Jobs {
    pub fn new(ctx: &egui::Context) -> Jobs {
        Jobs {
            tasks: Tasks::start(ctx.clone()),
            history: History::load(ctx),
            window: Progress::default(),
            results: HashMap::new(),
            freed: HashSet::new(),
            changes: Vec::new(),
            applied: Instant::now(),
            ids: HashMap::new(),
            ids_for: None,
            held: HashSet::new(),
            moving: HashSet::new(),
            leaving: HashSet::new(),
            looked: Vec::new(),
            looked_for: None,
        }
    }

    pub fn is_held(&self, photo: usize) -> bool {
        self.held.contains(&photo)
    }

    pub fn held(&self) -> &HashSet<usize> {
        &self.held
    }

    pub fn is_moving(&self, photo: usize) -> bool {
        self.moving.contains(&photo)
    }

    pub fn is_leaving(&self, photo: usize) -> bool {
        self.leaving.contains(&photo)
    }

    /// Whether photos may change their place just now.
    pub fn is_changing_files(&self) -> bool {
        self.tasks.running().is_some_and(|j| j.op != Op::Copy && !j.op.is_making())
    }
}

pub fn done_words(op: Op, n: usize, part: Part) -> String {
    let what = count(n, crate::tasks::unit(part));
    match op {
        Op::Undo if n == 1 => format!("{what} has its old name back"),
        Op::Undo => format!("{what} have their old names back"),
        _ => format!("{} {what}", op.done()),
    }
}

fn nth(n: usize) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

/// From, to, and whether nothing was copied or the copy was checked.
fn moved_to(change: &Change) -> Option<(PathBuf, PathBuf, bool)> {
    let job = &change.job;
    match job.op {
        Op::Move => {
            let is_sure = job.check || job.live().record.is_local();
            Some((change.old.clone(), job.items[change.item].to.first()?.clone(), is_sure))
        }
        Op::Rename | Op::Undo => Some((change.old.clone(), change.files.as_ref()?.main.clone(), true)),
        _ => None,
    }
}

impl App {
    pub fn item(&self, photo: usize) -> Item {
        let photo = &self.cull.photos[photo];
        Item {
            files: photo.files.clone(),
            name: photo.name.clone(),
            bytes: photo.bytes,
            time: (photo.own_time * 1000.0).round() as i64,
            ..Item::default()
        }
    }

    pub fn start_job(&mut self, order: Order) {
        if order.items.is_empty() {
            return;
        }
        self.tell_unsaved();
        let (op, n, is_quick) = (order.op, order.items.len(), order.is_quick);
        self.jobs.results.remove(&page_of(op));
        let waits = self.jobs.tasks.is_busy();
        let job = self.jobs.tasks.add(order);
        self.jobs.window.added(&job);
        if waits {
            let place = self.jobs.tasks.all().len();
            if place > 1 {
                let text = format!("{}, {}: waiting, {} in line", op.name(), count(n, job.unit()), nth(place));
                self.toast(text);
            }
        }
        log::write(&format!("new job: {} {n}{}", op.name(), if is_quick { ", quick" } else { "" }));
    }

    /// The job of a page that runs or waits, and how many go before it.
    pub fn job_of(&self, op: Op) -> Option<(usize, Arc<Job>)> {
        let fits = |job: &Arc<Job>| !job.is_quick && page_of(job.op) == op && !self.jobs.freed.contains(&job.number);
        self.jobs.tasks.all().into_iter().enumerate().find(|(_, job)| fits(job))
    }

    pub fn waiting_words(place: usize) -> String {
        format!("Waiting, {} in line", nth(place + 1))
    }

    /// Deletes photos for good. Asked for in the window for that before.
    pub fn delete_photos(&mut self, photos: &[usize]) {
        let photos = photos.iter().filter(|i| !self.jobs.is_leaving(**i));
        let items = photos.map(|i| self.item(*i)).collect();
        self.start_job(Order { op: Op::Delete, for_good: true, is_quick: true, items, ..Order::default() });
    }

    /// Gives photos new names, without their endings.
    pub fn rename_photos(&mut self, names: Vec<(usize, String)>) {
        let item = |(i, stem): (usize, String)| Item { stem, ..self.item(i) };
        let items = names.into_iter().filter(|(i, _)| !self.cull.is_gone(*i)).map(item).collect();
        self.start_job(Order { op: Op::Rename, items, ..Order::default() });
    }

    pub fn undo_rename(&mut self) {
        self.find_ids();
        let undo = &self.operations.undo;
        let item = |(path, stem): &(PathBuf, String)| {
            let photo = *self.jobs.ids.get(path)?;
            Some(Item { stem: stem.clone(), ..self.item(photo) })
        };
        let items = undo.iter().filter_map(item).collect();
        self.start_job(Order { op: Op::Undo, items, ..Order::default() });
    }

    /// Starts a job again for what is left of it.
    pub fn do_the_rest(&mut self, record: &crate::tasks::Record) {
        self.start_job(Order {
            op: record.op,
            check: record.check,
            for_good: record.for_good,
            is_quick: false,
            items: record.rest.clone(),
            to: record.to.clone(),
            recipe: record.recipe,
            at_once: record.at_once,
        });
    }

    // ---- what the jobs changed

    fn find_ids(&mut self) {
        if self.jobs.ids_for != Some(self.stamp) {
            self.jobs.ids_for = Some(self.stamp);
            let photos = &self.cull.photos;
            self.jobs.ids = self.cull.live().map(|i| (photos[i].files.main.clone(), i)).collect();
        }
    }

    pub fn tell_unsaved(&self) {
        let path = |i: &usize| self.cull.photos[*i].files.main.clone();
        if self.unsaved.is_empty() && self.saving.is_empty() && !self.jobs.tasks.is_unsaved() {
            return;
        }
        let ids = self.unsaved.keys().chain(&self.saving);
        self.jobs.tasks.set_unsaved(ids.filter(|i| **i < self.cull.photos.len()).map(path).collect());
    }

    /// Takes over what the jobs did since the last time.
    pub fn take_jobs(&mut self, ctx: &egui::Context) {
        const EVERY: Duration = Duration::from_secs(1);
        if self.scan.is_some() {
            return; // then it is known which photos there are
        }
        let (changes, over) = self.jobs.tasks.news();
        self.jobs.changes.extend(changes);
        let is_due = !over.is_empty() || self.jobs.applied.elapsed() >= EVERY;
        if !self.jobs.changes.is_empty() {
            if is_due {
                self.jobs.applied = Instant::now();
                let changes = std::mem::take(&mut self.jobs.changes);
                self.apply(changes);
            } else {
                ctx.request_repaint_after(EVERY);
            }
        }
        for job in over {
            self.job_is_over(&job);
        }
        self.look_at_jobs();
    }

    /// Notes which photos can't be marked just now.
    fn look_at_jobs(&mut self) {
        let all = self.jobs.tasks.all();
        let version = |job: &Arc<Job>| (job.number, job.live().version);
        let looked: Vec<(u64, u64)> = all.iter().map(version).collect();
        if self.jobs.looked == looked && self.jobs.looked_for == Some(self.stamp) {
            return;
        }
        self.jobs.looked = looked;
        self.jobs.looked_for = Some(self.stamp);
        self.find_ids();
        let jobs = &mut self.jobs;
        jobs.held.clear();
        jobs.moving.clear();
        jobs.leaving.clear();
        for job in all.iter().filter(|job| !job.op.is_making()) {
            let live = job.live();
            for (n, item) in job.items.iter().enumerate() {
                let state = &live.record.lines[n].state;
                if matches!(state, State::Failed(_) | State::Left) || item.part == Part::Stray {
                    continue;
                }
                let Some(id) = jobs.ids.get(live.path(n)).or_else(|| jobs.ids.get(&item.files.main)) else { continue };
                if job.op == Op::Move || (job.op == Op::Delete && item.part == Part::All) {
                    jobs.leaving.insert(*id);
                }
                if !live.is_running || (job.op == Op::Copy && *state == State::Done) {
                    continue;
                }
                jobs.held.insert(*id);
                if *state != State::Waiting {
                    jobs.moving.insert(*id);
                }
            }
        }
    }

    fn apply(&mut self, changes: Vec<Change>) {
        self.find_ids();
        let (mut gone, mut has_moved) = (Vec::new(), false);
        let mut undo: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
        let moves: Vec<_> = changes.iter().filter_map(moved_to).collect();
        let followed = self.copies.follow(&moves);
        for change in changes {
            let item = &change.job.items[change.item];
            if change.job.op.is_copying() {
                let is_local = change.job.live().record.is_local();
                if !followed.contains(&change.old) {
                    self.copies.add(item, change.job.check && !is_local);
                }
            }
            if change.job.op == Op::Copy || item.part == Part::Stray {
                continue;
            }
            let old = &change.old;
            undo.insert(old.clone(), change.files.as_ref().map(|f| f.main.clone()));
            let Some(id) = self.jobs.ids.get(old).copied() else { continue };
            let place = change.files.as_ref().and_then(|files| {
                let inside = |p: &&Arc<crate::places::Place>| files.main.starts_with(&p.path);
                self.places.iter().find(inside).cloned()
            });
            let (Some(files), Some(place)) = (change.files, place) else {
                gone.push(id);
                self.unsaved.remove(&id);
                continue;
            };
            has_moved = true;
            let photo = &mut self.cull.photos[id];
            if item.part == Part::All {
                photo.name = crate::files::file_name(&files.main);
                photo.files = files;
                photo.place = place;
            } else {
                let clock = photo.time - photo.own_time;
                let seen = photo.seen;
                *photo = Photo { place, seen, ..photo::read_again(&files, clock) };
                self.unsaved.remove(&id);
            }
        }
        self.keep_undo(&undo);
        if !gone.is_empty() {
            self.cull.remove(&gone, &self.settings);
        }
        if has_moved {
            self.loader.retry();
            self.cull.renamed(&self.settings);
        }
        self.stamp += 1;
        self.watcher.count_again();
        self.operations.refresh();
        self.file_page.refresh();
    }

    /// Follows photos whose old names can still be given back.
    fn keep_undo(&mut self, moved: &HashMap<PathBuf, Option<PathBuf>>) {
        self.operations.undo.retain_mut(|(path, _)| match moved.get(path) {
            Some(None) => false,
            Some(Some(now)) => {
                *path = now.clone();
                true
            }
            None => true,
        });
    }

    fn job_is_over(&mut self, job: &Arc<Job>) {
        let live = job.live();
        let record = &live.record;
        let done = |n: &usize| record.lines[*n].state == State::Done;
        let all = 0..job.items.len();
        match job.op {
            Op::Rename => {
                let named = |n: usize| (live.path(n).clone(), crate::files::stem_of(&job.items[n].files.main));
                self.operations.undo = all.filter(done).map(named).collect();
            }
            Op::Undo => {
                let back: HashSet<&PathBuf> = all.filter(done).map(|n| live.path(n)).collect();
                self.operations.undo.retain(|(path, _)| !back.contains(path));
            }
            _ => {}
        }
        let (n, failed) = (record.done(), record.failed());
        let part = job.items.first().map_or(Part::All, |i| i.part);
        let mut text = done_words(job.op, n, part);
        if failed > 0 {
            text += &format!(", {failed} failed");
        } else if n < job.items.len() {
            text += &format!(", {} stayed as they were", job.items.len() - n);
        }
        self.jobs.history.add(record.clone());
        drop(live);
        log::write(&format!("{text}."));
        if !job.is_quick && !self.jobs.freed.remove(&job.number) {
            self.jobs.results.insert(page_of(job.op), job.clone());
        }
        self.jobs.window.is_over(job);
        self.copies.look_again();
        self.operations.refresh();
        self.file_page.refresh();
    }
}

/// The page a job belongs to.
pub fn page_of(op: Op) -> Op {
    if op == Op::Undo { Op::Rename } else { op }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_line_are_told() {
        assert_eq!([1, 2, 3, 4, 11, 12, 22].map(nth), ["1st", "2nd", "3rd", "4th", "11th", "12th", "22nd"]);
        assert_eq!(done_words(Op::Undo, 1, Part::All), "1 photo has its old name back");
        assert_eq!(done_words(Op::Delete, 3, Part::Jpeg), "Deleted 3 JPEGs");
    }
}
