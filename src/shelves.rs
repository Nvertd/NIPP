//! What is in the folders photos may go to. Looked up in the background: the
//! folders that count first, then all there is below them, to show it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

/// Below a place, no more folders and files than this are looked at.
const MOST_FOLDERS: usize = 4000;
const MOST_FILES: usize = 150_000;

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// When it was changed, in milliseconds since 1970.
    pub time: i64,
}

/// A folder and what is directly in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelf {
    pub path: PathBuf,
    pub exists: bool,
    /// By their names in lowercase.
    pub files: HashMap<String, File>,
    pub folders: Vec<String>,
}

enum Ask {
    Forget,
    /// Just this folder, now.
    Look(PathBuf),
    /// All that is below this one, when there is time.
    Below(PathBuf),
}

enum News {
    Forgotten,
    Shelf(Shelf),
}

pub struct Shelves {
    ask: Sender<Ask>,
    news: Receiver<News>,
    known: HashMap<String, Arc<Shelf>>,
    asked: HashSet<(String, bool)>,
    /// News of before the last `forget` still on their way.
    old: usize,
    /// Grows with every news.
    pub version: u64,
}

/// What a path is known by, as Windows doesn't tell capitals apart.
pub fn key(path: &Path) -> String {
    let text = path.to_string_lossy().to_lowercase();
    let short = text.trim_end_matches(['\\', '/']);
    if short.is_empty() { text } else { short.to_owned() }
}

pub fn look(path: &Path) -> Shelf {
    let mut shelf = Shelf { path: path.to_owned(), ..Shelf::default() };
    let Ok(entries) = fs::read_dir(path) else { return shelf };
    shelf.exists = true;
    for entry in entries.flatten() {
        let Ok(about) = entry.metadata() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if about.is_dir() {
            if !name.starts_with('$') && name != "System Volume Information" {
                shelf.folders.push(name);
            }
        } else {
            let time = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let time = time.map_or(0, |t| t.as_millis() as i64);
            shelf.files.insert(name.to_lowercase(), File { name, size: about.len(), time });
        }
    }
    shelf.folders.sort_by_key(|f| f.to_lowercase());
    shelf
}

fn work(asks: &Receiver<Ask>, news: &Sender<News>, ctx: &egui::Context) {
    let mut todo: VecDeque<PathBuf> = VecDeque::new();
    let (mut folders, mut files) = (0, 0);
    loop {
        let ask = if todo.is_empty() {
            match asks.recv() {
                Ok(ask) => Some(ask),
                Err(_) => return,
            }
        } else {
            match asks.try_recv() {
                Ok(ask) => Some(ask),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        };
        let shelf = match ask {
            Some(Ask::Forget) => {
                todo.clear();
                (folders, files) = (0, 0);
                if news.send(News::Forgotten).is_err() {
                    return;
                }
                continue;
            }
            Some(Ask::Below(path)) => {
                todo.push_back(path);
                continue;
            }
            Some(Ask::Look(path)) => look(&path),
            None => {
                let Some(path) = todo.pop_front() else { continue };
                if folders >= MOST_FOLDERS || files >= MOST_FILES {
                    todo.clear();
                    continue;
                }
                let shelf = look(&path);
                folders += 1;
                files += shelf.files.len();
                todo.extend(shelf.folders.iter().map(|f| path.join(f)));
                shelf
            }
        };
        if news.send(News::Shelf(shelf)).is_err() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(if todo.is_empty() { 0 } else { 150 }));
    }
}

impl Shelves {
    pub fn start(ctx: &egui::Context) -> Shelves {
        let (ask, asks) = channel();
        let (send, news) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || work(&asks, &send, &ctx));
        Shelves { ask, news, known: HashMap::new(), asked: HashSet::new(), old: 0, version: 0 }
    }

    /// Takes over what was found since the last time.
    pub fn update(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Forgotten => self.old -= 1,
                News::Shelf(shelf) if self.old == 0 => {
                    self.known.insert(key(&shelf.path), Arc::new(shelf));
                    self.version += 1;
                }
                News::Shelf(_) => {}
            }
        }
    }

    /// Looks everything up again from now on.
    pub fn forget(&mut self) {
        self.known.clear();
        self.asked.clear();
        self.old += 1;
        self.version += 1;
        _ = self.ask.send(Ask::Forget);
    }

    fn want(&mut self, path: &Path, below: bool) {
        if self.asked.insert((key(path), below)) {
            let path = path.to_owned();
            _ = self.ask.send(if below { Ask::Below(path) } else { Ask::Look(path) });
        }
    }

    pub fn want_below(&mut self, path: &Path) {
        self.want(path, true);
    }

    /// This folder, if it was looked up. If not, it will be.
    pub fn get(&mut self, path: &Path) -> Option<Arc<Shelf>> {
        let found = self.known.get(&key(path)).cloned();
        if found.is_none() {
            self.want(path, false);
        }
        found
    }

    /// The folder if it is known already.
    pub fn known(&self, path: &Path) -> Option<&Arc<Shelf>> {
        self.known.get(&key(path))
    }

    #[cfg(test)]
    pub fn wait(&mut self) {
        for _ in 0..400 {
            self.update();
            if self.old == 0 && self.asked.iter().all(|(k, _)| self.known.contains_key(k)) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the folders were not looked up");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_found_again_after_forgetting() {
        let dir = std::env::temp_dir().join(format!("nipp-shelves-{}", std::process::id()));
        fs::create_dir_all(dir.join("Sub/Deep")).unwrap();
        fs::write(dir.join("Sub/A.ARW"), b"123").unwrap();
        let mut shelves = Shelves::start(&egui::Context::default());
        assert!(shelves.get(&dir).is_none());
        shelves.want_below(&dir);
        shelves.get(&dir.join("none"));
        shelves.wait();
        assert_eq!(shelves.get(&dir).unwrap().folders, ["Sub"]);
        assert!(!shelves.get(&dir.join("none")).unwrap().exists);
        thread::sleep(Duration::from_millis(50));
        shelves.update();
        assert_eq!(shelves.known(&dir.join("sub")).unwrap().files["a.arw"].size, 3);
        assert!(shelves.known(&dir.join("Sub/Deep")).is_some());

        fs::write(dir.join("B.ARW"), b"1").unwrap();
        shelves.forget();
        assert!(shelves.known(&dir).is_none());
        shelves.get(&dir);
        shelves.wait();
        assert!(shelves.known(&dir).unwrap().files.contains_key("b.arw"));
        fs::remove_dir_all(dir).unwrap();
    }
}
