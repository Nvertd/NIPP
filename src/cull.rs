//! The photos being culled: which are shown, in what order, which is open,
//! which are selected, and what is marked. Nothing here draws.

use std::collections::{HashMap, HashSet};

use crate::facts;
use crate::filter::{Attr, Filters, counts};
use crate::group::{self, Grouping, Memory, Stack};
use crate::marks::{Flag, Marks, Tag};
use crate::photo::Photo;
use crate::settings::{GoTo, Settings, Sort};

/// What a person did to the selected photos.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Flag(Option<Flag>),
    Stars(u8),
    Tag(Option<Tag>),
    AddKeywords(Vec<String>),
    RemoveKeyword(String),
}

/// Which photos to delete.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Doomed {
    #[default]
    Rejected,
    Unmarked,
    NonKeep,
}

impl Doomed {
    pub const ALL: [Doomed; 3] = [Doomed::Rejected, Doomed::Unmarked, Doomed::NonKeep];

    pub fn fits(self, marks: &Marks) -> bool {
        match self {
            Doomed::Rejected => marks.flag == Some(Flag::Reject),
            Doomed::Unmarked => *marks == Marks::default(),
            Doomed::NonKeep => marks.flag != Some(Flag::Keep),
        }
    }
}

#[derive(Default)]
pub struct Cull {
    /// In the order they were taken. Deleted photos stay, marked as gone, so
    /// that the numbers of the others don't change.
    pub photos: Vec<Photo>,
    gone: HashSet<usize>,
    /// Photos that another folder has as well, where the other one shows.
    twins: HashSet<usize>,
    is_mixed: bool,

    pub filters: Filters,
    /// The photo in view.
    pub current: Option<usize>,
    pub selected: HashSet<usize>,

    /// What the settings make of all photos, filtered or not.
    pub grouping: Grouping,
    memory: Memory,
    /// The photos shown, in order; and the same divided into stacks and
    /// groups. Without grouping each photo is its own.
    pub order: Vec<usize>,
    pub stacks: Vec<Vec<usize>>,
    pub groups: Vec<Vec<usize>>,
    stack_at: HashMap<usize, usize>,
    group_at: HashMap<usize, usize>,
    /// Whether `groups` holds more than one stack each.
    pub has_groups: bool,

    /// Counts for the filter panel.
    pub values: HashMap<Attr, Vec<(String, usize)>>,
    looked_at: u64,
    /// Changes whenever something above does.
    pub version: u64,
}

/// What the line above the photos is about.
#[derive(Debug, PartialEq)]
pub enum Headline {
    Text(String),
    /// One photo, where it is in the list, and what else there is to say.
    Photo {
        photo: usize,
        place: String,
        more: Vec<String>,
    },
}

impl Cull {
    pub fn new(photos: Vec<Photo>, settings: &Settings) -> Cull {
        let mut cull = Cull { photos, ..Cull::default() };
        cull.regroup(settings);
        cull
    }

    pub fn live(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.photos.len()).filter(|i| !self.gone.contains(i) && !self.twins.contains(i))
    }

    pub fn is_empty(&self) -> bool {
        self.live().next().is_none()
    }

    pub fn count(&self) -> usize {
        self.live().count()
    }

    /// After the grouping settings or the photos themselves changed.
    pub fn regroup(&mut self, settings: &Settings) {
        self.find_twins(settings.more.twins_once);
        let live: Vec<usize> = self.live().collect();
        self.grouping = group::group(&self.photos, &live, &settings.groups, &self.memory);
        self.arrange(settings);
        if self.current.is_some_and(|c| self.group_at.contains_key(&c)) {
            let group_at = &self.group_at;
            self.selected.retain(|i| group_at.contains_key(i));
        } else {
            self.fix_current();
        }
    }

    /// Finds photos that are in two of the open folders, going by name, time
    /// and size. If they should show once, the later folder's step aside.
    fn find_twins(&mut self, once: bool) {
        let mut places = self.photos.iter().map(|p| p.place.index);
        self.is_mixed = places.next().is_some_and(|first| places.any(|p| p != first));
        self.twins.clear();
        let mut first: HashMap<(String, i64, u64), usize> = HashMap::new();
        for i in 0..self.photos.len() {
            self.photos[i].has_twin = false;
            if self.gone.contains(&i) {
                continue;
            }
            let photo = &self.photos[i];
            let key = (photo.name.to_lowercase(), (photo.own_time * 1000.0).round() as i64, photo.bytes);
            let other = *first.entry(key.clone()).or_insert(i);
            if self.photos[other].place.index == self.photos[i].place.index {
                continue;
            }
            (self.photos[i].has_twin, self.photos[other].has_twin) = (true, true);
            let hidden = if self.photos[i].place.index > self.photos[other].place.index { i } else { other };
            first.insert(key, if hidden == i { other } else { i });
            if once {
                self.twins.insert(hidden);
            }
        }
    }

    /// Photos that are in two folders, counted once.
    pub fn count_twins(&self) -> usize {
        (0..self.photos.len()).filter(|i| self.photos[*i].has_twin && !self.gone.contains(i)).count() / 2
    }

    /// How many photos are from a folder, and how many of them another has.
    pub fn count_from(&self, place: usize) -> (usize, usize) {
        let own = || (0..self.photos.len()).filter(|i| self.photos[*i].place.index == place && !self.gone.contains(i));
        (own().count(), own().filter(|i| self.photos[*i].has_twin).count())
    }

    /// Whether photos are from more than one folder.
    pub fn is_mixed(&self) -> bool {
        self.is_mixed
    }

    /// Moves the times of all photos by the seconds set for their folders.
    /// They get new numbers that way: returns the new one of each old one.
    pub fn set_clocks(&mut self, clocks: &[i64], settings: &Settings) -> HashMap<usize, usize> {
        let gone = std::mem::take(&mut self.gone);
        let photos = std::mem::take(&mut self.photos).into_iter().enumerate();
        let mut photos: Vec<(usize, Photo)> = photos.filter(|(i, _)| !gone.contains(i)).collect();
        for (_, photo) in &mut photos {
            photo.time = photo.own_time + clocks.get(photo.place.index).copied().unwrap_or(0) as f64;
        }
        photos.sort_by(|(_, a), (_, b)| a.time.total_cmp(&b.time).then_with(|| a.files.main.cmp(&b.files.main)));
        let new: HashMap<usize, usize> = photos.iter().enumerate().map(|(new, (old, _))| (*old, new)).collect();
        self.photos = photos.into_iter().map(|(_, photo)| photo).collect();
        self.memory = Memory::default();
        self.current = self.current.and_then(|c| new.get(&c).copied());
        self.selected = self.selected.iter().filter_map(|i| new.get(i).copied()).collect();
        self.regroup(settings);
        new
    }

    /// Works out what is shown, after marks, filters or sorting changed.
    pub fn arrange(&mut self, settings: &Settings) {
        self.version += 1;
        let mut shown: Vec<usize> = self.live().filter(|i| self.filters.pass(&self.photos[*i])).collect();
        match settings.sort {
            Sort::Time => {}
            Sort::Name => shown.sort_by_cached_key(|i| self.photos[*i].name.to_lowercase()),
            Sort::Stars => shown.sort_by_key(|i| std::cmp::Reverse(self.photos[*i].marks.stars)),
        }
        self.has_groups = settings.grouping && settings.groups.groups;
        let (stack_of, group_of) = (&self.grouping.stack_of, &self.grouping.group_of);
        self.stacks = divide(&shown, |i| if settings.grouping { stack_of[&i] } else { i });
        self.groups = if self.has_groups {
            let firsts: Vec<usize> = (0..self.stacks.len()).collect();
            divide(&firsts, |s| group_of[&self.stacks[s][0]])
                .into_iter()
                .map(|group| group.into_iter().flat_map(|s| self.stacks[s].clone()).collect())
                .collect()
        } else {
            self.stacks.clone()
        };
        self.order = self.groups.concat();
        self.stack_at = places(&self.stacks);
        self.group_at = places(&self.groups);

        self.values.clear();
        for attr in Attr::PANEL.into_iter().chain(Attr::EXTRAS) {
            let list = counts(attr, self.live().map(|i| &self.photos[i]), self.filters.ticks(attr));
            self.values.insert(attr, list);
        }
    }

    /// The photos shown together with this one, itself included.
    pub fn stack_of(&self, photo: usize) -> &[usize] {
        self.stack_at.get(&photo).map_or(&[], |i| &self.stacks[*i])
    }

    pub fn group_of(&self, photo: usize) -> &[usize] {
        self.group_at.get(&photo).map_or(&[], |i| &self.groups[*i])
    }

    /// The whole stack of a photo, with photos that the filters hide.
    pub fn found_stack(&self, photo: usize) -> &Stack {
        &self.grouping.stacks[self.grouping.stack_of[&photo]]
    }

    /// Whether a group is no more than one stack, so it needs no mark of its own.
    pub fn is_one_stack(&self, group: &[usize]) -> bool {
        self.stack_of(group[0]).len() == group.len()
    }

    // ---- moving around

    /// After filters changed: stays with the photo if it still shows.
    pub fn fix_current(&mut self) {
        if !self.current.is_some_and(|c| self.group_at.contains_key(&c)) {
            self.current = self.order.first().copied();
        }
        self.selected = self.current.into_iter().collect();
        self.version += 1;
    }

    /// The same, but the grid then starts with nothing selected.
    pub fn settle(&mut self, in_photo_view: bool) {
        self.fix_current();
        if !in_photo_view {
            self.selected.clear();
        }
    }

    pub fn go(&mut self, photo: usize) {
        self.looked_at += 1;
        self.photos[photo].seen = self.looked_at;
        self.current = Some(photo);
        self.selected = HashSet::from([photo]);
        self.version += 1;
    }

    /// Where a group opens: at the photo last looked at.
    pub fn entrance(&self, group: &[usize]) -> usize {
        let mut best = group[0];
        for i in group {
            if self.photos[*i].seen > self.photos[best].seen {
                best = *i;
            }
        }
        best
    }

    /// What may be looked at next, nearest first: the others of the photo's
    /// group, and where the groups up to `reach` away open.
    pub fn around(&self, photo: usize, reach: isize) -> (Vec<usize>, Vec<usize>) {
        let nearest = |list: &[usize], at: usize| -> Vec<usize> {
            let sides = (1..list.len()).flat_map(|by| [at.checked_add(by), at.checked_sub(by)]);
            sides.flatten().filter_map(|i| list.get(i).copied()).collect()
        };
        let group = self.group_of(photo);
        let Some(at) = group.iter().position(|i| *i == photo) else { return Default::default() };
        let place = self.group_at[&photo];
        let groups = (1..=reach).flat_map(|by| [place.checked_add_signed(by), place.checked_add_signed(-by)]);
        let entrances = groups.flatten().filter_map(|i| self.groups.get(i)).map(|g| self.entrance(g)).collect();
        (nearest(group, at), entrances)
    }

    /// The photo `by` further, within `within` if given.
    pub fn step(&mut self, by: isize, only_group: bool) {
        let Some(current) = self.current else { return };
        // the first step only shows where it starts from, unless it goes to an end
        if self.selected.is_empty() && by.unsigned_abs() < self.order.len() {
            return self.go(current);
        }
        let list = if only_group { self.group_of(current) } else { &self.order };
        let Some(at) = list.iter().position(|i| *i == current) else { return };
        let next = list[at.saturating_add_signed(by).min(list.len() - 1)];
        self.go(next);
    }

    pub fn step_group(&mut self, by: isize) {
        if let Some(current) = self.current.filter(|_| self.selected.is_empty()) {
            return self.go(current);
        }
        let Some(at) = self.current.and_then(|c| self.group_at.get(&c)) else { return };
        let next = at.checked_add_signed(by).and_then(|i| self.groups.get(i));
        if let Some(photo) = next.map(|g| self.entrance(g)) {
            self.go(photo);
        }
    }

    // ---- selecting

    /// A click on a photo.
    pub fn click(&mut self, photo: usize, shift: bool, ctrl: bool) {
        self.version += 1;
        let place = |i: usize| self.order.iter().position(|o| *o == i);
        if shift && let (Some(a), Some(b)) = (self.current.and_then(place), place(photo)) {
            self.selected = self.order[a.min(b)..=a.max(b)].iter().copied().collect();
        } else if ctrl {
            if self.selected.contains(&photo) && self.selected.len() > 1 {
                self.selected.remove(&photo);
                if self.current == Some(photo) {
                    self.current = self.order.iter().copied().find(|i| self.selected.contains(i));
                }
            } else {
                self.selected.insert(photo);
                self.current = Some(photo);
            }
        } else {
            self.go(photo);
        }
    }

    pub fn select_all_of(&mut self, photos: &[usize]) {
        self.version += 1;
        if !self.current.is_some_and(|c| photos.contains(&c)) {
            self.current = photos.first().copied();
        }
        self.selected = photos.iter().copied().collect();
    }

    pub fn is_selected_whole(&self, photos: &[usize]) -> bool {
        self.selected.len() == photos.len() && photos.iter().all(|i| self.selected.contains(i))
    }

    /// Ends up with one photo selected, or none.
    pub fn deselect(&mut self, keep_current: bool) {
        self.version += 1;
        self.selected = if keep_current { self.current.into_iter().collect() } else { HashSet::new() };
    }

    // ---- marking

    /// The photos that marks go to.
    pub fn targets(&self) -> Vec<usize> {
        self.order.iter().copied().filter(|i| self.selected.contains(i)).collect()
    }

    /// Marks the selected photos and moves on if that is set. Returns the
    /// photos whose marks changed.
    pub fn change(
        &mut self,
        change: &Change,
        settings: &Settings,
        in_photo_view: bool,
        skip: &HashSet<usize>,
    ) -> Vec<usize> {
        let targets = self.targets();
        let Some(current) = self.current.filter(|_| !targets.is_empty()) else { return Vec::new() };
        let is_target = |i: &usize| targets.contains(i);
        let group = self.group_of(current).to_vec();
        let at = self.order.iter().position(|i| *i == current).unwrap_or(0);
        let after = self.order[at..].iter().copied().find(|i| !is_target(i));
        let before = self.order[..at].iter().rev().copied().find(|i| !is_target(i));
        let next_group = self.group_at.get(&current).and_then(|g| self.groups.get(g + 1)).map(|g| g[0]);

        let mut changed = Vec::new();
        for i in targets.iter().filter(|i| !skip.contains(i)) {
            let marks = &mut self.photos[*i].marks;
            let old = marks.clone();
            apply(marks, change);
            if *marks != old {
                changed.push(*i);
            }
        }
        self.arrange(settings);

        let is_shown = |cull: &Cull, i: Option<usize>| i.filter(|i| cull.group_at.contains_key(i));
        let advance = &settings.advance;
        if targets.len() == 1 && advance.on && advances(change, settings) {
            if advance.to == GoTo::Group && settings.grouping {
                if let Some(next) = is_shown(self, next_group) {
                    let next = self.entrance(self.group_of(next));
                    self.go(next);
                    return changed;
                }
            } else if let Some(next) = is_shown(self, after) {
                let stays_in_group = !(in_photo_view && settings.grouping) || group.contains(&next);
                if stays_in_group {
                    self.go(next);
                    return changed;
                }
                if advance.into_next_group {
                    let next = self.entrance(self.group_of(next));
                    self.go(next);
                    return changed;
                }
            }
        }
        // a filter can hide photos as soon as they are marked
        self.keep_place([after, before]);
        changed
    }

    /// Goes to one of these photos if the current one isn't shown anymore.
    fn keep_place(&mut self, nearby: [Option<usize>; 2]) {
        let shown = |cull: &Cull, i: &usize| cull.group_at.contains_key(i);
        if !self.current.is_some_and(|c| shown(self, &c)) {
            let next = nearby.into_iter().flatten().find(|i| shown(self, i)).or(self.order.first().copied());
            match next {
                Some(next) => self.go(next),
                None => self.current = None,
            }
        }
        let group_at = &self.group_at;
        self.selected.retain(|i| group_at.contains_key(i));
        self.version += 1;
    }

    // ---- deleting

    /// Those of the selected photos that are shown. Only these get deleted.
    pub fn doomed(&self, which: Doomed) -> Vec<usize> {
        self.targets().into_iter().filter(|i| which.fits(&self.photos[*i].marks)).collect()
    }

    /// After photos got other names, which can change what is shown.
    pub fn renamed(&mut self, settings: &Settings) {
        let at = self.current.and_then(|c| self.order.iter().position(|i| *i == c)).unwrap_or(0);
        let old = self.order.clone();
        self.arrange(settings);
        let is_shown = |i: &&usize| self.group_at.contains_key(i);
        let after = old[at.min(old.len())..].iter().find(is_shown).copied();
        let before = old[..at].iter().rev().find(is_shown).copied();
        self.keep_place([after, before]);
    }

    /// Takes photos out of the list.
    pub fn remove(&mut self, photos: &[usize], settings: &Settings) {
        let at = self.current.and_then(|c| self.order.iter().position(|i| *i == c)).unwrap_or(0);
        let stays = |i: &&usize| !photos.contains(i);
        let after = self.order[at.min(self.order.len())..].iter().find(stays).copied();
        let before = self.order[..at].iter().rev().find(stays).copied();
        self.gone.extend(photos);
        for i in photos {
            self.photos[*i].tiny = None;
        }
        let current = self.current;
        self.find_twins(settings.more.twins_once);
        let live: Vec<usize> = self.live().collect();
        self.grouping = group::group(&self.photos, &live, &settings.groups, &self.memory);
        self.arrange(settings);
        self.current = current;
        self.keep_place([after, before]);
        if self.selected.is_empty() {
            self.selected.extend(self.current);
        }
    }

    pub fn is_gone(&self, photo: usize) -> bool {
        self.gone.contains(&photo)
    }

    // ---- what to say

    /// The line above the photos: the whole stack or group if that is what
    /// is selected, else the photo.
    pub fn headline(&self, in_grid: bool) -> Headline {
        let Some(current) = self.current else { return Headline::Text(String::new()) };
        if self.selected.is_empty() {
            return Headline::Text("Nothing selected".to_owned());
        }
        let stack = self.stack_of(current);
        let group = self.group_of(current);
        let found = self.found_stack(current);
        let range = facts::bracket_range(&self.photos, found);
        if stack.len() > 1 && self.is_selected_whole(stack) {
            return Headline::Text(self.about_many(found.kind.name(), stack, &range));
        }
        if group.len() > 1 && self.is_selected_whole(group) {
            return Headline::Text(self.about_many("Group", group, ""));
        }
        let mut more = Vec::new();
        if in_grid && stack.len() > 1 {
            let range = if range.is_empty() { range } else { format!(", {range}") };
            more.push(format!("{}, {} photos{range}", found.kind.name(), stack.len()));
        }
        if let Some(problem) = &self.photos[current].problem {
            more.push(format!("Can't be opened: {problem}"));
        }
        Headline::Photo { photo: current, place: self.place(current), more }
    }

    /// Where a photo is among those shown, such as "3 / 11".
    pub fn place(&self, photo: usize) -> String {
        let place = self.order.iter().position(|i| *i == photo).unwrap_or(0) + 1;
        format!("{place} / {}", self.order.len())
    }

    fn about_many(&self, name: &str, photos: &[usize], range: &str) -> String {
        let (kept, rejected) = self.tally(photos);
        let by_time = |i: &&usize| **i; // numbers are in the order taken
        let first = &self.photos[*photos.iter().min_by_key(by_time).expect("not empty")];
        let last = &self.photos[*photos.iter().max_by_key(by_time).expect("not empty")];
        let mut parts =
            vec![name.to_owned(), format!("{} photos", photos.len()), facts::clocks(first, last), range.to_owned()];
        parts.extend((kept > 0).then(|| format!("{kept} kept")));
        parts.extend((rejected > 0).then(|| format!("{rejected} rejected")));
        parts.retain(|p| !p.is_empty());
        parts.join("   ")
    }

    /// How many of the photos have a mark of any kind.
    pub fn count_marked(&self, photos: &[usize]) -> usize {
        photos.iter().filter(|i| self.photos[**i].marks != Marks::default()).count()
    }

    /// How many photos are kept and how many rejected.
    pub fn tally(&self, photos: &[usize]) -> (usize, usize) {
        let of = |flag| photos.iter().filter(|i| self.photos[**i].marks.flag == Some(flag)).count();
        (of(Flag::Keep), of(Flag::Reject))
    }
}

fn apply(marks: &mut Marks, change: &Change) {
    match change {
        Change::Flag(flag) => marks.flag = *flag,
        Change::Stars(stars) => marks.stars = *stars,
        Change::Tag(tag) => marks.tag = *tag,
        Change::AddKeywords(words) => words.iter().for_each(|w| marks.add_keyword(w)),
        Change::RemoveKeyword(word) => marks.remove_keyword(word),
    }
}

/// Whether to move on after this change. Taking a mark away never does.
fn advances(change: &Change, settings: &Settings) -> bool {
    let after = &settings.advance;
    match change {
        Change::Flag(Some(Flag::Keep)) => after.after_keep,
        Change::Flag(Some(Flag::Reject)) => after.after_reject,
        Change::Stars(1..) => after.after_stars,
        Change::Tag(Some(_)) => after.after_color,
        Change::AddKeywords(_) => after.after_keyword,
        _ => false,
    }
}

/// Puts items with the same key together, in the order they first come up.
fn divide(items: &[usize], key: impl Fn(usize) -> usize) -> Vec<Vec<usize>> {
    let mut places: HashMap<usize, usize> = HashMap::new();
    let mut out: Vec<Vec<usize>> = Vec::new();
    for item in items {
        let at = *places.entry(key(*item)).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[at].push(*item);
    }
    out
}

fn places(lists: &[Vec<usize>]) -> HashMap<usize, usize> {
    lists.iter().enumerate().flat_map(|(n, list)| list.iter().map(move |i| (*i, n))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exif::Drive;
    use crate::filter::tests::photo;
    use std::sync::Arc;

    /// Two bursts of three, then two single photos, all far apart.
    fn cull() -> (Cull, Settings) {
        let mut photos = Vec::new();
        for (n, (time, shot)) in
            [(0.0, 1), (0.1, 2), (0.2, 3), (100.0, 1), (100.1, 2), (100.2, 3), (9000.0, 1), (18000.0, 1)]
                .into_iter()
                .enumerate()
        {
            let mut p = photo(&format!("{n}.ARW"), 86400.0 + time, Marks::default());
            let meta = Arc::get_mut(&mut p.meta).unwrap();
            (meta.sequence, meta.drive, meta.millis) = (Some(shot), Drive::Continuous, Some(0));
            photos.push(p);
        }
        let settings = Settings::default();
        (Cull::new(photos, &settings), settings)
    }

    const KEEP: Change = Change::Flag(Some(Flag::Keep));
    const REJECT: Change = Change::Flag(Some(Flag::Reject));

    #[test]
    fn bursts_are_groups_of_their_own() {
        let (cull, _) = cull();
        assert_eq!(cull.groups, [vec![0, 1, 2], vec![3, 4, 5], vec![6], vec![7]]);
        assert_eq!((cull.current, cull.selected.len()), (Some(0), 1));
        assert!(cull.is_one_stack(cull.group_of(4)));
        assert!(matches!(cull.headline(true), Headline::Photo { more, .. } if more == ["Burst, 3 photos"]));
    }

    #[test]
    fn the_nearest_photos_are_loaded_first() {
        let (mut cull, _) = cull();
        cull.go(5);
        assert_eq!(cull.around(1, 1), (vec![2, 0], vec![5]));
        assert_eq!(cull.around(3, 3), (vec![4, 5], vec![6, 0, 7]));
        assert_eq!(cull.around(7, 2), (vec![], vec![6, 5]));
    }

    #[test]
    fn marking_goes_on_to_the_next_photo() {
        let (mut cull, mut s) = cull();
        assert_eq!(cull.change(&KEEP, &s, true, &HashSet::new()), [0]);
        assert_eq!(cull.current, Some(1));
        cull.change(&Change::Stars(3), &s, true, &HashSet::new()); // off by default
        assert_eq!((cull.current, cull.photos[1].marks.stars), (Some(1), 3));
        cull.go(4); // the next group remembers this one
        cull.go(2);
        s.advance.into_next_group = false;
        cull.change(&REJECT, &s, true, &HashSet::new());
        assert_eq!(cull.current, Some(2));
        s.advance.into_next_group = true;
        cull.change(&KEEP, &s, true, &HashSet::new());
        assert_eq!(cull.current, Some(4));
        s.advance.to = GoTo::Group;
        cull.change(&KEEP, &s, true, &HashSet::new());
        assert_eq!(cull.current, Some(6));
        cull.change(&Change::Flag(None), &s, true, &HashSet::new());
        assert_eq!(cull.current, Some(6));
        assert!(cull.change(&Change::Flag(None), &s, true, &HashSet::new()).is_empty()); // nothing new
    }

    #[test]
    fn a_filter_hides_photos_once_they_are_marked() {
        let (mut cull, s) = cull();
        cull.filters.flip(Attr::Mark, "Undecided");
        cull.arrange(&s);
        cull.go(7);
        cull.change(&KEEP, &s, false, &HashSet::new());
        assert_eq!((cull.current, cull.order.len()), (Some(6), 7));
        cull.select_all_of(&cull.order.clone());
        cull.change(&KEEP, &s, false, &HashSet::new());
        assert_eq!((cull.current, cull.selected.len(), cull.order.len()), (None, 0, 0));
        assert!(cull.change(&KEEP, &s, false, &HashSet::new()).is_empty());
    }

    #[test]
    fn selecting_with_shift_and_ctrl() {
        let (mut cull, s) = cull();
        cull.click(2, false, false);
        cull.click(5, true, false);
        assert_eq!((cull.targets(), cull.current), (vec![2, 3, 4, 5], Some(2)));
        cull.click(2, false, true);
        assert_eq!((cull.targets(), cull.current), (vec![3, 4, 5], Some(3)));
        cull.change(&Change::AddKeywords(vec!["kart".into()]), &s, false, &HashSet::new());
        assert!(cull.photos[4].marks.has_keyword("Kart") && !cull.photos[2].marks.has_keyword("kart"));
        assert_eq!(cull.selected.len(), 3); // several photos stay selected
        cull.deselect(false);
        assert!(cull.targets().is_empty() && cull.change(&KEEP, &s, false, &HashSet::new()).is_empty());
    }

    #[test]
    fn only_selected_photos_that_show_are_deleted() {
        let (mut cull, s) = cull();
        for i in [1, 3, 7] {
            cull.go(i);
            cull.change(&REJECT, &s, false, &HashSet::new());
        }
        cull.go(0);
        cull.change(&Change::Flag(Some(Flag::Keep)), &s, false, &HashSet::new());
        cull.go(5);
        cull.change(&Change::Stars(2), &s, false, &HashSet::new());
        // the photo in view is the only one selected
        assert_eq!(Doomed::ALL.map(|which| cull.doomed(which)), [vec![], vec![], vec![5]]);
        let all = cull.order.clone();
        cull.select_all_of(&all);
        let doomed = Doomed::ALL.map(|which| cull.doomed(which));
        assert_eq!(doomed, [vec![1, 3, 7], vec![2, 4, 6], vec![1, 2, 3, 4, 5, 6, 7]]);
        cull.filters.text = "1.ARW".into();
        cull.arrange(&s);
        assert_eq!(cull.doomed(Doomed::Rejected), [1]);
        cull.filters.clear();
        cull.arrange(&s);

        cull.go(3);
        cull.remove(&[1, 3, 7], &s);
        assert_eq!((cull.order.clone(), cull.current), (vec![0, 2, 4, 5, 6], Some(4)));
        // what is left of a burst stays together
        assert_eq!(cull.groups[0], [0, 2]);
        cull.remove(&[0, 2, 4, 5, 6], &s);
        assert!(cull.is_empty() && cull.current.is_none());
    }

    #[test]
    fn new_names_can_leave_the_filter() {
        let (mut cull, s) = cull();
        cull.filters.text = "ARW".into();
        cull.arrange(&s);
        cull.select_all_of(&[2, 3]);
        cull.photos[2].name = "x".into();
        cull.renamed(&s);
        assert_eq!((cull.current, cull.targets()), (Some(3), vec![3]));
    }

    /// The photos of `cull()`, every other one from a second card.
    fn two_cards() -> (Cull, Settings) {
        use crate::places::Place;
        let (mut cull, settings) = cull();
        let places = [0, 1].map(|index| Arc::new(Place { index, name: format!("card {index}"), ..Place::default() }));
        for (i, photo) in cull.photos.iter_mut().enumerate() {
            photo.place = places[i % 2].clone();
        }
        cull.regroup(&settings);
        (cull, settings)
    }

    #[test]
    fn nothing_goes_across_two_cards() {
        let (cull, _) = two_cards();
        assert!(cull.is_mixed());
        assert_eq!(cull.groups.len(), 6);
        assert_eq!(cull.groups[0], [0, 2]);
        assert_eq!(cull.values[&Attr::Source], [("card 0".to_owned(), 4), ("card 1".to_owned(), 4)]);
    }

    #[test]
    fn a_photo_on_two_cards_shows_once() {
        let (mut cull, mut s) = two_cards();
        // photo 7 is a copy of photo 6
        (cull.photos[7].name, cull.photos[7].own_time) = (cull.photos[6].name.clone(), cull.photos[6].own_time);
        cull.regroup(&s);
        assert_eq!((cull.count(), cull.count_twins(), cull.count_from(1)), (7, 1, (4, 1)));
        assert!(cull.order.contains(&6) && !cull.order.contains(&7));
        // when one is deleted, the other takes its place
        cull.remove(&[6], &s);
        assert!(cull.order.contains(&7) && cull.count_twins() == 0);
        s.more.twins_once = false;
        let (mut cull, _) = two_cards();
        (cull.photos[7].name, cull.photos[7].own_time) = (cull.photos[6].name.clone(), cull.photos[6].own_time);
        cull.regroup(&s);
        assert_eq!((cull.count(), cull.count_twins()), (8, 1));
    }

    #[test]
    fn a_wrong_clock_can_be_set_right() {
        let (mut cull, s) = two_cards();
        cull.go(1);
        cull.remove(&[0], &s);
        let new = cull.set_clocks(&[0, 50_000], &s);
        // the second card's photos now all come after the first's
        assert_eq!(cull.photos.iter().map(|p| p.place.index).collect::<Vec<_>>(), [0, 0, 0, 1, 1, 1, 1]);
        assert_eq!((new.get(&0), new[&1], cull.current), (None, 3, Some(3)));
        assert_eq!(cull.photos[3].time - cull.photos[3].own_time, 50_000.0);
        assert_eq!(cull.selected.len(), 1);
    }

    #[test]
    fn the_grid_starts_with_nothing_selected() {
        let (mut cull, _) = cull();
        cull.settle(false);
        assert_eq!((cull.current, cull.selected.len()), (Some(0), 0));
        cull.step(1, false);
        assert_eq!((cull.current, cull.selected.len()), (Some(0), 1));
        cull.step(1, false);
        assert_eq!(cull.current, Some(1));
    }

    #[test]
    fn moving_by_group_and_photo() {
        let (mut cull, s) = cull();
        cull.go(2);
        cull.step(1, true);
        assert_eq!(cull.current, Some(2));
        cull.step(1, false);
        assert_eq!(cull.current, Some(3));
        cull.step_group(-1);
        assert_eq!(cull.current, Some(2)); // where it was left
        cull.step(-9, false);
        cull.step_group(-1);
        assert_eq!(cull.current, Some(0));
        cull.arrange(&Settings { grouping: false, ..s });
        assert_eq!(cull.groups.len(), 8);
    }
}
