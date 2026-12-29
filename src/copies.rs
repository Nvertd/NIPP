//! Which photos have been copied, and where to. A copy counts only while it
//! is there: the folders are listed again in the background.
//!
//! A photo is known by its name, its size and the time it was taken, all
//! three, whatever drive it is on.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::exif;
use crate::files::{file_name, is_jpeg};
use crate::log;
use crate::photo::Photo;
use crate::system;
use crate::tasks::Item;

/// A copy of a photo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    /// The name of the photo it was made of, in lowercase.
    name: String,
    /// 0 for JPEGs: marks change their size.
    size: u64,
    /// When it was taken, in milliseconds.
    time: i64,
    /// When the file was last changed, in seconds.
    changed: i64,
    /// The name of the copy.
    copy: String,
    checked: bool,
}

/// A folder with copies.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Folder {
    path: PathBuf,
    /// When the last one was made, by the clock on the wall.
    when: i64,
    copies: Vec<Known>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum There {
    /// Not looked yet.
    Unknown,
    Yes,
    NotFound,
    NotConnected,
}

/// How the copies in one folder stand, for the photos of a card or folder.
#[derive(Clone, Debug)]
pub struct Spot {
    pub path: PathBuf,
    pub when: i64,
    /// How many of the photos are there, or were.
    pub photos: usize,
    pub there: There,
}

/// How many photos are copied.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    pub all: usize,
    pub copied: usize,
    pub checked: usize,
    pub spots: Vec<Spot>,
}

type Listing = HashMap<String, u64>;
type Seen = (PathBuf, There, Listing);

/// A search for copies made with other programs.
struct Search {
    found: Receiver<Vec<(PathBuf, Known)>>,
    stop: Arc<AtomicBool>,
}

pub struct Copies {
    folders: Vec<Folder>,
    /// Folder and copy, by what a photo is known by.
    index: HashMap<(String, u64, i64), Vec<(usize, usize)>>,
    listings: HashMap<PathBuf, (There, Listing)>,
    looking: Option<Receiver<Seen>>,
    is_stale: bool,
    search: Option<Search>,
    /// Grows with every change.
    pub version: u64,
    ctx: egui::Context,
}

fn size_of(path: &Path, size: u64) -> u64 {
    if is_jpeg(path) { 0 } else { size }
}

impl Copies {
    fn path() -> PathBuf {
        log::data_folder().join("copies.json")
    }

    pub fn load(ctx: &egui::Context) -> Copies {
        let text = fs::read_to_string(Self::path()).ok();
        let read = |text: String| serde_json::from_str(&text).inspect_err(|e| log::write(&format!("ERROR copies.json: {e}")));
        let folders = text.and_then(|text| read(text).ok()).unwrap_or_default();
        Copies::new(folders, ctx.clone())
    }

    fn new(folders: Vec<Folder>, ctx: egui::Context) -> Copies {
        let mut copies = Copies {
            folders,
            index: HashMap::new(),
            listings: HashMap::new(),
            looking: None,
            is_stale: true,
            search: None,
            version: 0,
            ctx,
        };
        copies.make_index();
        copies
    }

    fn save(&self) {
        let text = serde_json::to_string(&self.folders).expect("these are plain values");
        if let Err(e) = fs::write(Self::path(), text) {
            log::write(&format!("ERROR saving copies.json: {e}"));
        }
    }

    fn make_index(&mut self) {
        self.index.clear();
        for (f, folder) in self.folders.iter().enumerate() {
            for (c, copy) in folder.copies.iter().enumerate() {
                let key = (copy.name.clone(), copy.size, copy.time);
                self.index.entry(key).or_default().push((f, c));
            }
        }
        self.version += 1;
    }

    /// Notes the copies a job just made of a photo.
    pub fn add(&mut self, item: &Item, checked: bool) {
        for to in &item.to {
            let Ok(about) = fs::metadata(to) else { continue };
            let changed = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let known = Known {
                name: file_name(&item.files.main).to_lowercase(),
                size: size_of(to, about.len()),
                time: item.time,
                changed: changed.map_or(0, |t| t.as_secs() as i64),
                copy: file_name(to),
                checked,
            };
            self.note(to.parent().unwrap_or(Path::new("")), known, about.len());
        }
    }

    /// Files got another name or folder: from, to, and whether that is sure
    /// to have gone well. Copies among them stay copies of the same photos.
    /// Returns the old paths of those.
    pub fn follow(&mut self, moves: &[(PathBuf, PathBuf, bool)]) -> HashSet<PathBuf> {
        // all are taken out first, as names can go from one to the next
        let mut taken = Vec::new();
        for (old, new, is_sure) in moves {
            let (dir, name) = (old.parent().unwrap_or(Path::new("")), file_name(old));
            let Some(folder) = self.folders.iter_mut().find(|f| f.path == dir) else { continue };
            let Some(at) = folder.copies.iter().position(|c| c.copy.eq_ignore_ascii_case(&name)) else { continue };
            let Ok(about) = fs::metadata(new) else { continue };
            let known = folder.copies.swap_remove(at);
            // a file that only took the name of a copy is not that copy
            if known.size == size_of(new, about.len()) {
                let known = Known { copy: file_name(new), checked: known.checked && *is_sure, ..known };
                taken.push((old, new, known, about.len()));
            }
        }
        let mut followed = HashSet::new();
        for (old, new, known, size) in taken {
            self.note(new.parent().unwrap_or(Path::new("")), known, size);
            followed.insert(old.clone());
        }
        if !followed.is_empty() {
            self.folders.retain(|f| !f.copies.is_empty());
            self.make_index();
        }
        followed
    }

    fn note(&mut self, dir: &Path, known: Known, size: u64) {
        let at = self.folders.iter().position(|f| f.path == dir).unwrap_or_else(|| {
            self.folders.push(Folder { path: dir.to_owned(), ..Folder::default() });
            self.folders.len() - 1
        });
        let listing = self.listings.entry(dir.to_owned()).or_insert_with(|| (There::Yes, Listing::new()));
        listing.0 = There::Yes;
        listing.1.insert(known.copy.to_lowercase(), size);
        let folder = &mut self.folders[at];
        folder.when = system::now();
        let same = |c: &Known| c.copy.eq_ignore_ascii_case(&known.copy);
        match folder.copies.iter().position(same) {
            Some(old) => folder.copies[old] = known,
            None => folder.copies.push(known),
        }
        self.is_stale = true;
    }

    /// Looks up which copies are there, in the background.
    pub fn look_again(&mut self) {
        self.is_stale = true;
    }

    pub fn is_looking(&self) -> bool {
        self.looking.is_some() || self.is_stale
    }

    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// Takes in what was found. Returns how many copies a search found.
    pub fn update(&mut self) -> Option<usize> {
        if self.is_stale && self.looking.is_none() {
            self.is_stale = false;
            self.make_index();
            if !self.folders.is_empty() {
                self.save();
                self.look();
            }
        }
        if let Some(looking) = &self.looking {
            loop {
                match looking.try_recv() {
                    Ok((path, there, listing)) => {
                        self.listings.insert(path, (there, listing));
                        self.version += 1;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        self.looking = None;
                        self.version += 1;
                        break;
                    }
                }
            }
        }
        let found = self.search.as_ref()?.found.try_recv();
        if found == Err(std::sync::mpsc::TryRecvError::Empty) {
            return None;
        }
        self.search = None;
        let found = found.unwrap_or_default();
        let n = found.len();
        for (dir, known) in found {
            let size = known.size;
            let has = |f: &Folder| f.path == dir && f.copies.iter().any(|c| c.copy.eq_ignore_ascii_case(&known.copy));
            if !self.folders.iter().any(has) {
                self.note(&dir, known, size);
            }
        }
        self.is_stale = true;
        Some(n)
    }

    fn look(&mut self) {
        let (tell, looking) = channel();
        let ctx = self.ctx.clone();
        let paths: Vec<PathBuf> = self.folders.iter().map(|f| f.path.clone()).collect();
        thread::spawn(move || {
            // a drive that doesn't answer must not hold up the others
            const LONGEST: Duration = Duration::from_secs(3);
            let mut by_drive: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
            for path in paths {
                by_drive.entry(system::root(&path)).or_default().push(path);
            }
            for (root, paths) in by_drive {
                let (tell, ctx) = (tell.clone(), ctx.clone());
                thread::spawn(move || {
                    let (say, heard) = channel();
                    let all = paths.clone();
                    thread::spawn(move || {
                        let is_there = root.is_dir();
                        all.into_iter().try_for_each(|path| say.send(list(path, is_there)))
                    });
                    let until = Instant::now() + LONGEST;
                    for path in paths {
                        let left = until.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
                        let seen = heard.recv_timeout(left);
                        let _ = tell.send(seen.unwrap_or((path, There::NotConnected, Listing::new())));
                    }
                    drop(tell);
                    ctx.request_repaint();
                });
            }
        });
        self.looking = Some(looking);
    }

    fn there(&self, folder: usize) -> There {
        self.listings.get(&self.folders[folder].path).map_or(There::Unknown, |l| l.0)
    }

    /// Whether this copy is still there and what it was.
    fn is_there(&self, folder: usize, copy: usize) -> bool {
        let (folder, copy) = (&self.folders[folder], &self.folders[folder].copies[copy]);
        let size = self.listings.get(&folder.path).and_then(|(_, l)| l.get(&copy.copy.to_lowercase()));
        size.is_some_and(|size| copy.size == 0 || *size == copy.size)
    }

    fn of(&self, photo: &Photo) -> &[(usize, usize)] {
        let size = size_of(&photo.files.main, photo.main_bytes);
        let key = (photo.name.to_lowercase(), size, (photo.own_time * 1000.0).round() as i64);
        self.index.get(&key).map_or(&[], |all| all)
    }

    /// A folder with a copy of this photo, best a checked one.
    pub fn copy_of(&self, photo: &Photo) -> Option<&Path> {
        let is_itself = |f: usize, c: usize| {
            self.folders[f].path == photo.folder() && self.folders[f].copies[c].copy.eq_ignore_ascii_case(&photo.name)
        };
        let there = self.of(photo).iter().filter(|(f, c)| !is_itself(*f, *c) && self.is_there(*f, *c));
        let best = there.max_by_key(|(f, c)| self.folders[*f].copies[*c].checked);
        best.map(|(f, _)| &*self.folders[*f].path)
    }

    /// Counts how many of these photos have copies.
    pub fn tally<'a>(&self, photos: impl Iterator<Item = &'a Photo>) -> Tally {
        self.count(photos.map(|photo| {
            let is_itself = |f: usize| self.folders[f].path == photo.folder();
            self.of(photo).iter().copied().filter(|(f, _)| !is_itself(*f)).collect()
        }))
    }

    /// The same for files that were only listed: name, size and when changed.
    pub fn tally_files(&self, files: &[(String, u64, i64)]) -> Tally {
        let mut known: HashMap<(&str, u64, i64), Vec<(usize, usize)>> = HashMap::new();
        for (f, folder) in self.folders.iter().enumerate() {
            for (c, copy) in folder.copies.iter().enumerate() {
                known.entry((&copy.name, copy.size, copy.changed)).or_default().push((f, c));
            }
        }
        let of = |(name, size, changed): &(String, u64, i64)| {
            let size = size_of(Path::new(name), *size);
            // cards keep even seconds only
            let near = [0, -1, 1].map(|by| known.get(&(name, size, changed + by)));
            near.into_iter().flatten().next().cloned().unwrap_or_default()
        };
        self.count(files.iter().map(of))
    }

    fn count(&self, photos: impl Iterator<Item = Vec<(usize, usize)>>) -> Tally {
        let mut tally = Tally::default();
        let mut by_folder: HashMap<usize, usize> = HashMap::new();
        for all in photos {
            tally.all += 1;
            let there: Vec<_> = all.iter().filter(|(f, c)| self.is_there(*f, *c)).collect();
            tally.copied += usize::from(!there.is_empty());
            tally.checked += usize::from(there.iter().any(|(f, c)| self.folders[*f].copies[*c].checked));
            for (f, c) in all {
                let is_seen = self.there(f) == There::Yes;
                if !is_seen || self.is_there(f, c) {
                    *by_folder.entry(f).or_default() += 1;
                }
            }
        }
        let spot = |(f, photos): (usize, usize)| {
            let folder = &self.folders[f];
            Spot { path: folder.path.clone(), when: folder.when, photos, there: self.there(f) }
        };
        tally.spots = by_folder.into_iter().map(spot).collect();
        let is_lost = |s: &Spot| matches!(s.there, There::NotFound | There::NotConnected);
        tally.spots.sort_by(|a, b| (is_lost(a), -a.when, &a.path).cmp(&(is_lost(b), -b.when, &b.path)));
        tally
    }

    /// Looks for copies of these photos in a folder.
    pub fn search(&mut self, dir: PathBuf, photos: &[&Photo]) {
        let mut wanted: HashMap<(u64, i64), Vec<String>> = HashMap::new();
        for photo in photos {
            let size = size_of(&photo.files.main, photo.main_bytes);
            let key = (size, (photo.own_time * 1000.0).round() as i64);
            wanted.entry(key).or_default().push(photo.name.to_lowercase());
        }
        let originals: HashSet<PathBuf> = photos.iter().map(|p| p.files.main.clone()).collect();
        let (tell, found) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (ctx, stopped) = (self.ctx.clone(), stop.clone());
        log::write(&format!("look for copies in {}", dir.display()));
        thread::spawn(move || {
            let _ = tell.send(find(&dir, &wanted, &originals, &stopped));
            ctx.request_repaint();
        });
        self.search = Some(Search { found, stop });
    }

    pub fn stop_search(&mut self) {
        if let Some(search) = self.search.take() {
            search.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn list(path: PathBuf, is_there: bool) -> Seen {
    if !is_there {
        return (path, There::NotConnected, Listing::new());
    }
    let Ok(entries) = fs::read_dir(&path) else { return (path, There::NotFound, Listing::new()) };
    let size = |e: fs::DirEntry| Some((e.file_name().to_string_lossy().to_lowercase(), e.metadata().ok()?.len()));
    let listing = entries.flatten().filter_map(size).collect();
    (path, There::Yes, listing)
}

fn find(
    dir: &Path,
    wanted: &HashMap<(u64, i64), Vec<String>>,
    originals: &HashSet<PathBuf>,
    stop: &AtomicBool,
) -> Vec<(PathBuf, Known)> {
    let sizes: HashSet<u64> = wanted.keys().map(|(size, _)| *size).collect();
    let mut found = Vec::new();
    for entry in WalkDir::new(dir).into_iter().flatten() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let path = entry.path();
        let kind = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !(kind == "arw" || is_jpeg(path)) || originals.contains(path) {
            continue;
        }
        let Ok(about) = entry.metadata() else { continue };
        let size = size_of(path, about.len());
        if !sizes.contains(&size) {
            continue;
        }
        let read = exif::Source::open(path).ok().and_then(|mut s| exif::read(&mut s).ok());
        let Some(time) = read.and_then(|m| m.precise_time()) else { continue };
        let time = (time * 1000.0).round() as i64;
        let Some(names) = wanted.get(&(size, time)) else { continue };
        // a burst has several at the same moment, so the name has to fit
        let name = file_name(path).to_lowercase();
        let stem = |n: &str| n.rsplit_once('.').map_or(n, |(stem, _)| stem).to_owned();
        let same = names.iter().find(|n| **n == name).or(names.iter().find(|n| name.contains(&stem(n))));
        let Some(of) = same.or(names.first().filter(|_| names.len() == 1 && size > 0)) else { continue };
        let changed = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let known = Known {
            name: of.clone(),
            size,
            time,
            changed: changed.map_or(0, |t| t.as_secs() as i64),
            copy: file_name(path),
            checked: false,
        };
        found.push((path.parent().unwrap_or(dir).to_owned(), known));
    }
    log::write(&format!("found {} copies", found.len()));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::PhotoFiles;
    use crate::filter::tests::photo;
    use crate::marks::Marks;

    #[test]
    fn copies_count_only_while_they_are_there() {
        let dir = std::env::temp_dir().join(format!("nipp-test-{}-copies", std::process::id()));
        fs::create_dir_all(dir.join("to")).unwrap();
        let mut photos: Vec<Photo> = ["A1.ARW", "A2.ARW"].map(|n| photo(n, 1000.5, Marks::default())).into();
        let mut copies = Copies::new(Vec::new(), egui::Context::default());
        for p in &mut photos {
            p.main_bytes = 4;
            p.own_time = p.time;
            let to = dir.join("to").join(format!("x_{}", p.name));
            fs::write(&to, "data").unwrap();
            let files = PhotoFiles { main: p.files.main.clone(), jpeg: None };
            copies.add(&Item { files, to: vec![to], time: 1_000_500, ..Item::default() }, p.name == "A1.ARW");
        }
        copies.make_index();
        let tally = copies.tally(photos.iter());
        assert_eq!((tally.all, tally.copied, tally.checked, tally.spots.len()), (2, 2, 1, 1));
        // copies that are renamed or moved stay copies, also when names go round
        let at = |name: &str| dir.join(name);
        let [a, b, c] = ["to/x_A1.ARW", "to/x_A2.ARW", "new.ARW"].map(at);
        let mut go = |moves: &[(&PathBuf, &PathBuf)]| {
            let moves: Vec<_> = moves.iter().map(|(old, new)| (old.to_path_buf(), new.to_path_buf(), true)).collect();
            copies.follow(&moves).len()
        };
        assert_eq!(go(&[(&a, &b), (&b, &a), (&c, &a)]), 2);
        fs::rename(&b, &c).unwrap();
        assert_eq!(go(&[(&b, &c)]), 1);
        assert_eq!(copies.copy_of(&photos[0]), Some(&*dir));
        fs::copy(&c, &b).unwrap();
        let back = [(c, a.clone(), true), (a, b, true)];
        assert_eq!(copies.follow(&back).len(), 2);
        assert_eq!(copies.folders.len(), 1);
        // another photo of the same name isn't copied
        assert!(copies.copy_of(&Photo { main_bytes: 5, ..photo("A1.ARW", 1000.5, Marks::default()) }).is_none());

        let look = |copies: &mut Copies| {
            let seen = list(dir.join("to"), true);
            copies.listings.insert(seen.0, (seen.1, seen.2));
        };
        fs::remove_file(dir.join("to/x_A1.ARW")).unwrap();
        look(&mut copies);
        assert!(copies.copy_of(&photos[0]).is_none() && copies.copy_of(&photos[1]).is_some());
        fs::remove_dir_all(dir.join("to")).unwrap();
        look(&mut copies);
        let tally = copies.tally(photos.iter());
        assert_eq!((tally.copied, tally.spots[0].there, tally.spots[0].photos), (0, There::NotFound, 2));
        fs::remove_dir_all(dir).unwrap();
    }
}
