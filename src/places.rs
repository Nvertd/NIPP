//! Where photos come from: the folders that are open, and the memory cards
//! and drives that are plugged in, which a thread keeps an eye on.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::icons::Icon;
use crate::photo;
use crate::system::{self, Volume};

/// How often to look for cards and drives.
const PAUSE: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Card,
    Stick,
    #[default]
    Folder,
}

impl Kind {
    pub fn icon(self) -> Icon {
        match self {
            Kind::Card => Icon::Card,
            Kind::Stick => Icon::Stick,
            Kind::Folder => Icon::Folder,
        }
    }
}

/// A folder that is open, as the photos from it show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub index: usize,
    pub path: PathBuf,
    /// The same for the same card, whatever letter it gets.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// A letter or number that stands for it, and its color.
    pub badge: String,
}

const COLORS: [Color32; 5] = [
    Color32::from_rgb(0x4c, 0x8d, 0xff),
    Color32::from_rgb(0xf5, 0x83, 0x2a),
    Color32::from_rgb(0x3f, 0xb9, 0x50),
    Color32::from_rgb(0x9a, 0x5c, 0xf5),
    Color32::from_rgb(0xf4, 0x72, 0xb6),
];

impl Place {
    pub fn color(&self) -> Color32 {
        color(self.index)
    }
}

pub fn color(index: usize) -> Color32 {
    COLORS[index % COLORS.len()]
}

/// The badge of each folder: the letter of its drive, or its number where
/// that says nothing.
pub fn badges(paths: &[PathBuf]) -> Vec<String> {
    let letters: Vec<Option<char>> = paths.iter().map(|p| system::letter(p)).collect();
    let badge = |(i, letter): (usize, &Option<char>)| match letter {
        Some(c) if letters.iter().filter(|other| *other == letter).count() == 1 => c.to_string(),
        _ => (i + 1).to_string(),
    };
    letters.iter().enumerate().map(badge).collect()
}

/// Name, size and time of change of each photo on a drive.
pub type Files = Arc<Vec<(String, u64, i64)>>;

/// A card or drive that can be taken out.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub volume: Volume,
    pub kind: Kind,
    /// Where its photos are.
    pub folder: PathBuf,
    /// Not known until they are counted.
    pub photos: Option<Files>,
    pub free: Option<u64>,
}

impl Drive {
    pub fn title(&self) -> String {
        title(&self.volume)
    }
}

/// "E: SONY A"
fn title(volume: &Volume) -> String {
    match (system::letter(&volume.root), volume.name.as_str()) {
        (Some(letter), "") => format!("{letter}:"),
        (Some(letter), name) => format!("{letter}: {name}"),
        (None, name) => name.to_owned(),
    }
}

#[derive(Default)]
struct State {
    volumes: Vec<Volume>,
    drives: Vec<Drive>,
    /// Folders to look for, and those that are there.
    wanted: Vec<PathBuf>,
    here: HashSet<PathBuf>,
    counts: HashMap<(PathBuf, u32), Files>,
    has_looked: bool,
    is_closed: bool,
    look_now: bool,
}

/// What is plugged in, as far as is known.
pub struct Watcher(Arc<(Mutex<State>, Condvar)>);

impl Drop for Watcher {
    fn drop(&mut self) {
        self.state().is_closed = true;
        self.0.1.notify_all();
    }
}

fn lock(shared: &(Mutex<State>, Condvar)) -> MutexGuard<'_, State> {
    shared.0.lock().unwrap_or_else(|e| e.into_inner())
}

impl Watcher {
    pub fn start(ctx: egui::Context) -> Watcher {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let own = shared.clone();
        thread::spawn(move || watch(&own, &ctx));
        Watcher(shared)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0)
    }

    pub fn drives(&self) -> Vec<Drive> {
        self.state().drives.clone()
    }

    /// Whether the drives were looked for at all yet.
    pub fn has_looked(&self) -> bool {
        self.state().has_looked
    }

    /// Counts the photos on the drives again, because they changed.
    pub fn count_again(&self) {
        let mut state = self.state();
        state.counts.clear();
        state.look_now = true;
        self.0.1.notify_all();
    }

    /// Sets the folders to look for. Answers for those looked for before.
    pub fn are_here(&self, folders: &[PathBuf]) -> Vec<bool> {
        let mut state = self.state();
        if state.wanted != folders {
            state.wanted = folders.to_vec();
            state.look_now = true;
            self.0.1.notify_all();
        }
        folders.iter().map(|f| state.here.contains(f)).collect()
    }

    /// Whether the drive of this folder was taken out.
    pub fn is_gone(&self, folder: &Path) -> bool {
        let state = self.state();
        state.has_looked
            && match system::letter(folder) {
                Some(letter) => !state.volumes.iter().any(|v| system::letter(&v.root) == Some(letter)),
                None => !cfg!(windows) && !folder.exists(),
            }
    }

    /// Tells the same card again, even if it comes back with another letter.
    pub fn id_of(&self, folder: &Path) -> String {
        let volumes = self.state().volumes.clone();
        id_of(folder, &volumes)
    }

    /// Where the folder with this id is now.
    pub fn find(&self, id: &str, path: &Path) -> PathBuf {
        let volumes = self.state().volumes.clone();
        find(id, path, &volumes)
    }

    pub fn places(&self, paths: &[PathBuf]) -> Vec<Arc<Place>> {
        let state = self.state();
        let volumes = state.volumes.clone();
        let badges = badges(paths);
        let names: Vec<String> = paths
            .iter()
            .map(|path| match state.drives.iter().find(|d| d.folder == *path || d.volume.root == *path) {
                Some(drive) => drive.title(),
                None => folder_name(path),
            })
            .collect();
        let place = |(index, path): (usize, &PathBuf)| {
            let is_same = names.iter().filter(|n| **n == names[index]).count() > 1;
            Arc::new(Place {
                index,
                path: path.clone(),
                id: id_of(path, &volumes),
                name: if is_same { path.display().to_string() } else { names[index].clone() },
                kind: kind_of(path, &state.drives),
                badge: badges[index].clone(),
            })
        };
        paths.iter().enumerate().map(place).collect()
    }
}

/// The last part of a path, or all of it for a whole drive.
pub fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn kind_of(path: &Path, drives: &[Drive]) -> Kind {
    let on = drives.iter().filter(|d| path.starts_with(&d.volume.root)).max_by_key(|d| d.volume.root.as_os_str().len());
    on.map_or(Kind::Folder, |d| d.kind)
}

fn id_of(folder: &Path, volumes: &[Volume]) -> String {
    let letter = system::letter(folder);
    let volume = volumes.iter().find(|v| letter.is_some() && system::letter(&v.root) == letter);
    let text = folder.to_string_lossy();
    match volume.filter(|v| v.is_removable && v.serial != 0) {
        Some(volume) => format!("{:08X}{}", volume.serial, text[2..].trim_end_matches('\\').to_lowercase()),
        None if letter.is_some() => text.trim_end_matches('\\').to_lowercase(),
        None => text.into_owned(),
    }
}

fn find(id: &str, path: &Path, volumes: &[Volume]) -> PathBuf {
    let serial = id.get(..8).filter(|_| system::letter(Path::new(id)).is_none());
    let serial = serial.and_then(|s| u32::from_str_radix(s, 16).ok());
    let volume = serial.and_then(|s| volumes.iter().find(|v| v.serial == s && v.is_removable));
    match (volume.and_then(|v| system::letter(&v.root)), system::letter(path)) {
        (Some(now), Some(_)) => PathBuf::from(format!("{now}{}", &path.to_string_lossy()[1..])),
        _ => path.to_owned(),
    }
}

fn watch(shared: &(Mutex<State>, Condvar), ctx: &egui::Context) {
    loop {
        let volumes = system::volumes();
        let mut drives: Vec<Drive> = volumes.iter().filter_map(drive).collect();
        let wanted = lock(shared).wanted.clone();
        let here: HashSet<PathBuf> = wanted.into_iter().filter(|f| f.is_dir()).collect();
        let mut state = lock(shared);
        for drive in &mut drives {
            drive.photos = state.counts.get(&(drive.volume.root.clone(), drive.volume.serial)).cloned();
        }
        state.counts.retain(|key, _| drives.iter().any(|d| (&d.volume.root, d.volume.serial) == (&key.0, key.1)));
        if state.drives != drives || state.here != here || !state.has_looked {
            state.here = here;
            state.drives = drives.clone();
            ctx.request_repaint();
        }
        state.volumes = volumes;
        state.has_looked = true;
        if state.is_closed {
            return;
        }
        drop(state);

        let mut has_counted = false;
        for drive in drives.iter().filter(|d| d.photos.is_none()) {
            let files = Arc::new(photo::list(&drive.folder, || lock(shared).is_closed));
            lock(shared).counts.insert((drive.volume.root.clone(), drive.volume.serial), files);
            has_counted = true;
        }
        if has_counted {
            continue;
        }
        let mut state = lock(shared);
        if !std::mem::take(&mut state.look_now) {
            state = shared.1.wait_timeout(state, PAUSE).unwrap_or_else(|e| e.into_inner()).0;
            state.look_now = false;
        }
        if state.is_closed {
            return;
        }
    }
}

/// A drive for the home page, if it is one that can be taken out. Some card
/// readers say that they are built in, so a camera's folder counts too.
fn drive(volume: &Volume) -> Option<Drive> {
    let dcim = volume.root.join("DCIM");
    let is_card = dcim.is_dir();
    if !volume.is_removable && !is_card {
        return None;
    }
    Some(Drive {
        kind: if is_card { Kind::Card } else { Kind::Stick },
        folder: if is_card { dcim } else { volume.root.clone() },
        photos: None,
        free: system::free_space(&volume.root),
        volume: volume.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(root: &str, serial: u32, is_removable: bool) -> Volume {
        Volume { root: root.into(), name: "SONY".into(), serial, is_removable }
    }

    #[test]
    fn badges_are_letters_unless_two_are_the_same() {
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(badges(&paths(&[r"E:\DCIM", r"f:\DCIM"])), ["E", "F"]);
        assert_eq!(badges(&paths(&[r"D:\a", r"E:\DCIM", r"D:\b"])), ["1", "E", "3"]);
        assert_eq!(badges(&paths(&["/media/a"])), ["1"]);
    }

    #[test]
    fn a_card_is_known_by_its_number() {
        let first = [volume(r"E:\", 0xAB12, true), volume(r"D:\", 7, false)];
        let id = id_of(Path::new(r"E:\DCIM\"), &first);
        assert_eq!(id, r"0000AB12\dcim");
        // another card in the same reader is not the same folder
        assert_ne!(id, id_of(Path::new(r"E:\DCIM"), &[volume(r"E:\", 0xCD, true)]));
        // the same card in another reader is
        assert_eq!(find(&id, Path::new(r"E:\DCIM"), &[volume(r"G:\", 0xAB12, true)]), Path::new(r"G:\DCIM"));
        assert_eq!(id_of(Path::new(r"D:\Photos"), &first), r"d:\photos");
        assert_eq!(find(r"d:\photos", Path::new(r"D:\Photos"), &first), Path::new(r"D:\Photos"));
        assert_eq!(id_of(Path::new("/media/Card"), &[]), "/media/Card");
    }
}
