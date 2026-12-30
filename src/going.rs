//! Where each photo goes when copying or moving, and what is in its way.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::facts::count;
use crate::formats;
use crate::files::{PhotoFiles, file_name, is_jpeg};
use crate::names::{self, Letters, Once, Piece};
use crate::photo::Photo;
use crate::places::Kind;
use crate::shelves::{File, Shelf, Shelves, key};
use crate::system;

/// Whose rules apply here.
const SYSTEM: &str = if cfg!(target_os = "macos") && !cfg!(test) { "macOS" } else { "Windows" };
/// The longest path it takes.
const LONGEST: usize = if cfg!(target_os = "macos") && !cfg!(test) { 1000 } else { 259 };

/// All settings of the Copy or Move page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// Folders as they were typed. Moving uses the first one.
    pub to: Vec<String>,
    pub name: Vec<Piece>,
    pub letters: Letters,
    pub skip_copied: bool,
    pub check: bool,
    /// How new files are made, when exporting and converting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<formats::Look>,
    /// Whether new files go into the folder of their photo.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub beside: bool,
}

impl Default for Plan {
    fn default() -> Self {
        let name = names::presets().swap_remove(0).1;
        Plan { to: vec![String::new()], name, letters: Letters::AsTheyAre, skip_copied: true, check: true, look: None, beside: false }
    }
}

impl Plan {
    pub fn is_same(&self, other: &Plan) -> bool {
        if self.look.is_some() {
            let to = |p: &Plan| p.to.first().map(|t| t.trim().to_owned()).unwrap_or_default();
            return self.look == other.look
                && self.beside == other.beside
                && (self.beside || to(self) == to(other))
                && names::is_same(&self.name, &other.name)
                && self.letters == other.letters;
        }
        let to = |p: &Plan| p.to.iter().map(|t| t.trim().to_owned()).collect::<Vec<_>>();
        to(self) == to(other)
            && names::is_same(&self.name, &other.name)
            && (self.letters, self.skip_copied, self.check) == (other.letters, other.skip_copied, other.check)
    }

    pub fn in_words(&self) -> String {
        let to: Vec<&str> = self.to.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
        if let Some(look) = &self.look {
            let mut words = vec![look.in_words()];
            words.extend(look.embedded.then(|| "camera's embedded JPEG".to_owned()));
            words.extend(look.resize.then(|| format!("{} px", look.edge)));
            words.push(look.used_space().name().to_owned());
            words.push(if self.beside { "same folder".to_owned() } else { to.first().unwrap_or(&"no folder").to_string() });
            words.push(names::in_words(&self.name));
            return words.join(", ");
        }
        let mut words = vec![if to.is_empty() { "No folder".to_owned() } else { to.join(" and ") }];
        if !self.check {
            words.push("copies not verified".to_owned());
        }
        let name = names::in_words(&self.name);
        words.push(if name.is_empty() { "empty name".to_owned() } else { name });
        words.join(", ")
    }
}

/// What to do with names that are taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clash {
    Number,
    Card,
    LeaveOut,
    Replace,
}

/// Why a photo stays out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    /// Its tick was taken away.
    Off,
    CopiedBefore,
    /// The same file is there already.
    Same,
    Clash,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub photo: usize,
    /// The new name without its ending.
    pub stem: String,
    /// Its folder at each place. `None` where it is already.
    pub to: Vec<Option<PathBuf>>,
    pub out: Option<Out>,
    /// Whether its name is taken.
    pub clash: bool,
    /// Whether something has to be done before anything can start.
    pub asks: bool,
    pub why: String,
    /// Endings of all its files, the main one first.
    pub endings: Vec<String>,
    pub replaces: bool,
}

impl Row {
    pub fn goes(&self) -> bool {
        self.out.is_none()
    }

    pub fn name(&self) -> String {
        format!("{}{}", self.stem, self.endings.first().map_or("", String::as_str))
    }

    /// Its new path at each place it goes to.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.to.iter().flatten().map(|dir| dir.join(self.name())).collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Going {
    pub rows: Vec<Row>,
    /// The folders as they are, or why they can't be.
    pub places: Vec<Result<PathBuf, String>>,
    /// Why nothing can start.
    pub error: String,
    /// Whether folders still have to be looked up.
    pub waits: bool,
    /// Whether a taken name can't be replaced: another photo wants it too,
    /// or it belongs to a photo that is open.
    pub is_own: bool,
    /// Photos for which a folder is left out, as they have no value for it.
    pub short: usize,
}

impl Going {
    pub fn clashes(&self) -> usize {
        self.rows.iter().filter(|r| r.clash).count()
    }

    pub fn leaves_out(&self, why: Out) -> usize {
        self.rows.iter().filter(|r| r.out == Some(why)).count()
    }
}

/// What to work with, besides the settings.
pub struct Given<'a> {
    pub photos: &'a [Photo],
    pub sent: &'a [usize],
    /// All open photos, also those that weren't sent.
    pub open: &'a HashMap<String, usize>,
    pub off: &'a HashSet<usize>,
    pub clash: Option<Clash>,
    pub once: Once,
    /// Files that jobs in line will write, and what they are copies of.
    pub reserved: &'a HashMap<String, PathBuf>,
    /// Where NIPP copied a photo to before, if that is still there.
    pub copy_of: &'a dyn Fn(&Photo) -> Option<PathBuf>,
}

/// The endings of all files that belong to a photo. Reads nothing from disk:
/// a raw has an `.xmp` file if it was there when looked, or once it is marked.
pub fn endings(files: &PhotoFiles, folder: Option<&Shelf>) -> Vec<String> {
    let ending = |path: &Path| path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    let mut all = vec![ending(&files.main)];
    let has = |name: &str| folder.is_none_or(|f| f.files.contains_key(&name.to_lowercase()));
    all.extend(files.jpeg.iter().filter(|j| has(&file_name(j))).map(|j| ending(j)));
    if !is_jpeg(&files.main)
        && let Some(folder) = folder
    {
        let xmp = file_name(&files.main.with_extension("xmp"));
        let found = folder.files.get(&xmp.to_lowercase());
        all.extend(found.map(|f| ending(Path::new(&f.name))));
    }
    all
}

/// What is wrong with a folder as it was typed, or where it is.
pub fn folder(typed: &str) -> Result<PathBuf, String> {
    let text = typed.trim();
    if text.is_empty() {
        return Err("Choose a folder".to_owned());
    }
    if cfg!(not(windows)) && !cfg!(test) || (cfg!(test) && text.starts_with('/')) {
        return if text.starts_with('/') {
            Ok(PathBuf::from(text))
        } else {
            Err("Type a whole path, such as /Users/me/Pictures".to_owned())
        };
    }
    let text = text.replace('/', "\\");
    let mut start = text.chars();
    let (letter, colon, slash) = (start.next().unwrap_or(' '), start.next(), start.next());
    let rest = if letter.is_ascii_alphabetic() && colon == Some(':') && matches!(slash, None | Some('\\')) {
        let root = PathBuf::from(format!("{}:\\", letter.to_ascii_uppercase()));
        if !cfg!(test) && !root.exists() {
            return Err(format!("There is no drive {}:", letter.to_ascii_uppercase()));
        }
        &text[2..]
    } else if let Some(share) = text.strip_prefix(r"\\")
        && share.split('\\').filter(|p| !p.is_empty()).count() >= 2
    {
        share
    } else {
        return Err(r"Type a whole path, such as D:\Photos".to_owned());
    };
    if rest.contains(['/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err(r#"A folder can't have / : * ? " < > | in its name"#.to_owned());
    }
    let short = text.trim_end_matches('\\');
    Ok(PathBuf::from(if short.len() == 2 { format!("{short}\\") } else { short.to_owned() }))
}

fn join(base: &Path, folders: &[String]) -> PathBuf {
    folders.iter().fold(base.to_owned(), |path, folder| path.join(folder))
}

/// Whether a file is a copy of this photo: the same size, and changed at the
/// same time. Cards keep times to 2 seconds, and may be off by whole hours.
fn is_same_file(size: u64, time: i64, file: &File) -> bool {
    const HOUR: i64 = 3_600_000;
    let off = (time - file.time).abs();
    let rest = off % HOUR;
    size == file.size && (off <= 2000 || (off <= 14 * HOUR && (rest <= 2000 || HOUR - rest <= 2000)))
}

/// `plan` without looking anything up twice: `shelves` remember.
pub fn plan(plan: &Plan, given: &Given, is_move: bool, shelves: &mut Shelves) -> Going {
    let mut going = Going::default();
    let made = plan.look.map(|look| look.format.ending().to_owned());
    // new files beside their photos: one place for each open folder
    let mut homes: Vec<PathBuf> = Vec::new();
    if plan.beside {
        for id in given.sent {
            let home = &given.photos[*id].place.path;
            if !homes.contains(home) {
                homes.push(home.clone());
            }
        }
    }
    let one = is_move || made.is_some();
    let typed = if one { &plan.to[..plan.to.len().min(1)] } else { &plan.to[..] };
    going.places = typed.iter().map(|to| folder(to)).collect();
    if plan.beside {
        going.places = homes.iter().cloned().map(Ok).collect();
    }
    if going.places.is_empty() {
        going.places.push(folder(""));
    }
    let places: Vec<PathBuf> = going.places.iter().flatten().cloned().collect();
    let has_all = places.len() == going.places.len();
    let on: Vec<(usize, &Photo)> =
        given.sent.iter().filter(|i| !given.off.contains(i)).map(|i| (*i, &given.photos[*i])).collect();
    let dead = names::about_dead(&names::dead_tokens(&plan.name, &on, given.once));

    let mut used: HashSet<String> = HashSet::new();
    let (mut n, mut bad, mut first_bad) = (0, 0, String::new());
    for id in given.sent {
        let photo = &given.photos[*id];
        let here = shelves.get(photo.folder());
        going.waits |= here.is_none();
        let mut row =
            Row { photo: *id, endings: endings(&photo.files, here.as_deref()), ..Row::default() };
        if let Some(ending) = &made {
            row.endings = vec![ending.clone()];
        }
        let home = homes.iter().position(|h| *h == photo.place.path).unwrap_or(0);
        if given.off.contains(id) {
            row.stem = names::stem(&photo.name).to_owned();
            row.out = Some(Out::Off);
            going.rows.push(row);
            continue;
        }
        let target = names::target(&plan.name, plan.letters, *id, photo, n, given.once);
        n += 1;
        row.stem = target.stem;
        going.short += target.is_short as usize;
        let folders: Vec<PathBuf> = match plan.beside {
            true => vec![join(photo.folder(), &target.folders)],
            false => places.iter().map(|place| join(place, &target.folders)).collect(),
        };
        // with one place for each open folder, a photo only goes to its own
        let at_home = |to: Vec<Option<PathBuf>>| match plan.beside {
            true => (0..homes.len()).map(|n| if n == home { to[0].clone() } else { None }).collect(),
            false => to,
        };
        let too_long = folders.iter().map(|f| f.join(row.name()).to_string_lossy().chars().count()).max();
        let problem = target.problem.or_else(|| {
            let long = too_long.filter(|n| *n > LONGEST)?;
            Some(format!("The path is too long for {SYSTEM}, {long} of {LONGEST} characters"))
        });
        if !has_all || problem.is_some() {
            if let Some(problem) = problem {
                bad += 1;
                if first_bad.is_empty() {
                    first_bad = problem.clone();
                }
                (row.why, row.asks) = (problem, true);
            }
            row.to = if has_all { at_home(folders.into_iter().map(Some).collect()) } else { Vec::new() };
            going.rows.push(row);
            continue;
        }

        let shelf: Vec<_> = folders.iter().map(|f| shelves.get(f)).collect();
        going.waits |= shelf.iter().any(Option::is_none);
        let own_file = here.as_ref().and_then(|h| h.files.get(&file_name(&photo.files.main).to_lowercase())).cloned();
        let name = |stem: &str, ending: &str| format!("{stem}{ending}").to_lowercase();
        let path = |f: usize, stem: &str, ending: &str| key(&folders[f].join(format!("{stem}{ending}")));
        let main = row.endings[0].clone();
        // where it is already
        let is_own = |f: usize| given.open.get(&path(f, &row.stem, &main)) == Some(id);
        let is_queued = |f: usize| given.reserved.get(&path(f, &row.stem, &main)) == Some(&photo.files.main);
        let is_same = |f: usize| {
            let there = shelf[f].as_ref().and_then(|s| s.files.get(&name(&row.stem, &main)));
            let (Some(there), Some(own)) = (there, &own_file) else { return false };
            // a JPEG gets marks written into it, and then has another size
            is_same_file(own.size, own.time, there)
        };
        let all = 0..folders.len();
        let left: Vec<usize> = all.clone().filter(|f| made.is_some() || !is_own(*f) && !is_queued(*f) && !is_same(*f)).collect();
        let stays = all.clone().any(is_own);
        let copied = if made.is_none() && plan.skip_copied && !stays { (given.copy_of)(photo) } else { None };
        if let Some(to) = copied {
            let folder = to.parent().unwrap_or(&to).display().to_string();
            (row.out, row.why) = (Some(Out::CopiedBefore), format!("Already copied to {folder}"));
        } else if left.is_empty() {
            let why = if stays {
                "Already in this folder"
            } else if all.clone().any(is_same) {
                "Already there, the same file"
            } else {
                "Already in the queue"
            };
            (row.out, row.why) = (Some(Out::Same), why.to_owned());
        } else {
            let is_open = |f: usize, stem: &str, ending: &str| {
                let path = path(f, stem, ending);
                given.open.contains_key(&path) || used.contains(&path)
            };
            // one name for all files of a photo, so one of them is enough
            let is_taken = |stem: &str| {
                left.iter().any(|f| {
                    row.endings.iter().any(|ending| {
                        shelf[*f].as_ref().is_some_and(|s| s.files.contains_key(&name(stem, ending)))
                            || given.reserved.contains_key(&path(*f, stem, ending))
                            || is_open(*f, stem, ending)
                    })
                })
            };
            let free = |stem: &str| {
                let numbered = |n: usize| format!("{stem}_{n}");
                numbered((1..).find(|n| !is_taken(&numbered(*n))).unwrap_or(1))
            };
            if is_taken(&row.stem) {
                row.clash = true;
                let own = left.iter().any(|f| row.endings.iter().any(|e| is_open(*f, &row.stem, e)));
                going.is_own |= own;
                match given.clash {
                    Some(Clash::LeaveOut) => (row.out, row.why) = (Some(Out::Clash), "Name taken, left out".to_owned()),
                    Some(Clash::Number) => {
                        row.stem = free(&row.stem);
                        row.why = format!("Name taken, gets {}", &row.stem[row.stem.rfind('_').unwrap_or(0)..]);
                    }
                    Some(Clash::Card) => {
                        let with = format!("{}_{}", row.stem, card_name(photo));
                        row.stem = if is_taken(&with) { free(&with) } else { with };
                        row.why = "Name taken, gets the card's name".to_owned();
                    }
                    Some(Clash::Replace) if !own => {
                        row.replaces = true;
                        row.why = "Replaces the one there".to_owned();
                    }
                    _ => (row.why, row.asks) = ("Name taken".to_owned(), true),
                }
            }
        }
        if row.goes() {
            for f in &left {
                used.extend(row.endings.iter().map(|e| path(*f, &row.stem, e)));
            }
        }
        row.to = at_home(folders.iter().enumerate().map(|(f, folder)| left.contains(&f).then(|| folder.clone())).collect());
        going.rows.push(row);
    }

    let twin = |n: usize| {
        let here = going.places[n].as_ref().ok()?;
        let first = going.places[..n].iter().position(|p| p.as_ref().is_ok_and(|p| key(p) == key(here)))?;
        Some(format!("Place {} is the same folder as place {}", n + 1, first + 1))
    };
    let place = |n: usize| match &going.places[n] {
        Err(why) if n == 0 => Some(why.clone()),
        Err(why) => Some(format!("Place {}: {why}", n + 1)),
        Ok(_) => twin(n),
    };
    let hollow = names::hollow(&plan.name).map(str::to_owned);
    let bad = (bad > 0).then(|| format!("{}. This stops {}.", first_bad.trim_end_matches('.'), count(bad, "photo")));
    let error = (0..going.places.len()).find_map(place).or(hollow);
    going.error = error.or(Some(dead).filter(|d| !d.is_empty())).or(bad).unwrap_or_default();
    going
}

/// What to add to a name to tell the cards apart.
fn card_name(photo: &Photo) -> String {
    let place = &photo.place;
    let name = match place.kind {
        Kind::Folder => crate::places::folder_name(&place.path),
        _ => place.name.split_once(": ").map_or(place.name.as_str(), |(_, name)| name).to_owned(),
    };
    let clean: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    let clean = clean.trim_end_matches(['-', '.', ' ']).to_owned();
    if clean.is_empty() { place.badge.clone() } else { clean }
}

/// Whether moving between these happens without copying.
pub fn is_same_drive(photos: &[&Photo], to: &Path) -> bool {
    let root = system::root(to);
    !photos.is_empty() && photos.iter().all(|p| system::root(&p.files.main) == root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{Chip, Token};
    use std::fs;
    use std::sync::Arc;

    struct Desk {
        dir: PathBuf,
        photos: Vec<Photo>,
        shelves: Shelves,
        off: HashSet<usize>,
        clash: Option<Clash>,
        reserved: HashMap<String, PathBuf>,
        copied: Option<PathBuf>,
    }

    impl Desk {
        fn new(name: &str) -> Desk {
            let dir = std::env::temp_dir().join(format!("nipp-going-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("card/100")).unwrap();
            let photos = ["A.ARW", "B.ARW", "C.ARW"].map(|name| {
                let main = dir.join("card/100").join(name);
                fs::write(&main, name.repeat(9)).unwrap();
                let mut photo = crate::filter::tests::photo(name, 0.0, crate::marks::Marks::default());
                photo.name = name.to_owned();
                photo.files = PhotoFiles { main, jpeg: None };
                photo.place = Arc::new(crate::places::Place { path: dir.join("card"), ..Default::default() });
                photo
            });
            fs::write(dir.join("card/100/A.xmp"), b"x").unwrap();
            Desk {
                photos: photos.into(),
                shelves: Shelves::start(&egui::Context::default()),
                off: HashSet::new(),
                clash: None,
                reserved: HashMap::new(),
                copied: None,
                dir,
            }
        }

        fn go(&mut self, to: &[&str], name: &[Piece]) -> Going {
            let to = to.iter().map(|t| self.dir.join(t).display().to_string()).collect();
            let wish = Plan { to, name: name.to_vec(), ..Plan::default() };
            let paths = self.photos.iter().enumerate();
            let open: HashMap<String, usize> = paths.map(|(i, p)| (key(&p.files.main), i)).collect();
            loop {
                let copy_of = |photo: &Photo| self.copied.clone().filter(|_| photo.name == "B.ARW");
                let given = Given {
                    photos: &self.photos,
                    sent: &[0, 1, 2],
                    open: &open,
                    off: &self.off,
                    clash: self.clash,
                    once: Once::default(),
                    reserved: &self.reserved,
                    copy_of: &copy_of,
                };
                let going = plan(&wish, &given, false, &mut self.shelves);
                if !going.waits {
                    return going;
                }
                self.shelves.wait();
            }
        }

        fn put(&mut self, path: &str, text: &str) {
            let path = self.dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
            self.shelves.forget();
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn name() -> Vec<Piece> {
        vec![Piece::Token(Chip::new(Token::Name))]
    }

    #[test]
    fn photos_go_with_all_their_files() {
        let mut desk = Desk::new("all");
        let going = desk.go(&["pc", "backup"], &[Piece::Text("New\\".into()), name().remove(0)]);
        assert_eq!((going.error.as_str(), going.clashes()), ("", 0));
        assert_eq!(going.rows[0].endings, [".ARW", ".xmp"]);
        assert_eq!(going.rows[0].paths(), [desk.dir.join("pc/New/A.ARW"), desk.dir.join("backup/New/A.ARW")]);
        desk.off.insert(0);
        let going = desk.go(&["pc"], &name());
        assert_eq!((going.rows[0].out, going.rows.iter().filter(|r| r.goes()).count()), (Some(Out::Off), 2));
    }

    #[test]
    fn new_files_go_beside_their_photo() {
        let mut desk = Desk::new("made");
        desk.put("card/100/B.tif", "older");
        let photos = &desk.photos;
        let paths = photos.iter().enumerate();
        let open: HashMap<String, usize> = paths.map(|(i, p)| (key(&p.files.main), i)).collect();
        let look = formats::Look { format: formats::Format::Tiff, ..Default::default() };
        let mut wish = Plan { look: Some(look), beside: true, name: name(), ..Plan::default() };
        let mut go = |wish: &Plan, clash| {
            loop {
                let given = Given {
                    photos,
                    sent: &[0, 1],
                    open: &open,
                    off: &desk.off,
                    clash,
                    once: Once::default(),
                    reserved: &desk.reserved,
                    copy_of: &|_| None,
                };
                let going = plan(wish, &given, false, &mut desk.shelves);
                if !going.waits {
                    return going;
                }
                desk.shelves.wait();
            }
        };
        let going = go(&wish, None);
        assert_eq!(going.error, "");
        assert_eq!(going.rows[0].paths(), [desk.dir.join("card/100/A.tif")]);
        assert!(!going.rows[0].clash && going.rows[1].asks && !going.is_own);
        assert_eq!(go(&wish, Some(Clash::Number)).rows[1].name(), "B_1.tif");
        assert!(go(&wish, Some(Clash::Replace)).rows[1].replaces);
        (wish.beside, wish.to) = (false, vec![desk.dir.join("out").display().to_string()]);
        assert_eq!(go(&wish, None).rows[1].paths(), [desk.dir.join("out/B.tif")]);
    }

    #[test]
    fn a_taken_name_asks_first() {
        let mut desk = Desk::new("clash");
        desk.put("pc/a.arw", "something else");
        desk.put("pc/A_1.xmp", "taken as well");
        let going = desk.go(&["pc"], &name());
        assert!(going.rows[0].asks && !going.rows[1].asks && !going.is_own);
        desk.clash = Some(Clash::Number);
        assert_eq!(desk.go(&["pc"], &name()).rows[0].name(), "A_2.ARW");
        desk.clash = Some(Clash::Card);
        assert_eq!(desk.go(&["pc"], &name()).rows[0].name(), "A_card.ARW");
        desk.clash = Some(Clash::LeaveOut);
        assert_eq!(desk.go(&["pc"], &name()).rows[0].out, Some(Out::Clash));
        desk.clash = Some(Clash::Replace);
        assert!(desk.go(&["pc"], &name()).rows[0].replaces);
        // two photos that want the same name can't replace each other
        let going = desk.go(&["other"], &[Piece::Text("same".into())]);
        assert!(going.is_own && !going.rows[0].asks && going.rows[1].asks);
    }

    #[test]
    fn the_same_file_is_left_out() {
        let mut desk = Desk::new("same");
        fs::create_dir_all(desk.dir.join("pc")).unwrap();
        let (from, to) = (desk.dir.join("card/100/A.ARW"), desk.dir.join("pc/A.ARW"));
        fs::copy(&from, &to).unwrap();
        let time = fs::metadata(&from).unwrap().modified().unwrap() + std::time::Duration::from_secs(7200);
        fs::File::options().write(true).open(&to).unwrap().set_modified(time).unwrap();
        desk.shelves.forget();
        let going = desk.go(&["pc"], &name());
        assert_eq!((going.rows[0].out, going.rows[0].why.as_str()), (Some(Out::Same), "Already there, the same file"));
        // at another place it is still missing
        let going = desk.go(&["pc", "backup"], &name());
        assert_eq!(going.rows[0].paths(), [desk.dir.join("backup/A.ARW")]);
        // its own folder
        assert!(desk.go(&["card/100"], &name()).rows.iter().all(|r| r.why == "Already in this folder"));
        desk.copied = Some(desk.dir.join("old/B.ARW"));
        assert_eq!(desk.go(&["pc"], &name()).rows[1].out, Some(Out::CopiedBefore));
        let queued = desk.dir.join("later/C.ARW");
        desk.reserved.insert(key(&queued), desk.photos[2].files.main.clone());
        assert_eq!(desk.go(&["later"], &name()).rows[2].why, "Already in the queue");
    }

    #[test]
    fn folders_are_checked_as_typed() {
        assert_eq!(folder(" "), Err("Choose a folder".to_owned()));
        assert_eq!(folder(r"d:\Photos\"), Ok(PathBuf::from(r"d:\Photos")));
        assert_eq!(folder("D:"), Ok(PathBuf::from(r"D:\")));
        assert_eq!(folder(r"\\server\share\x"), Ok(PathBuf::from(r"\\server\share\x")));
        assert!(folder("Photos").unwrap_err().starts_with("Type a whole path"));
        assert!(folder(r"D:\a?b").unwrap_err().starts_with("A folder can't have"));
        let mut desk = Desk::new("places");
        assert_eq!(desk.go(&["pc", "x", "PC"], &name()).error, "Place 3 is the same folder as place 1");
        let long = [Piece::Text("x".repeat(190) + "\\" + &"y".repeat(100))];
        assert!(desk.go(&["pc"], &long).error.starts_with("The path is too long for Windows"));
    }
}
