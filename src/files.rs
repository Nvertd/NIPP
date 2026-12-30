//! Everything NIPP changes on disk: marks in `.xmp` files and inside JPEGs,
//! deleting photos and renaming them.
//!
//! Marks have a thread of their own. The rest is done by the thread for jobs,
//! see `tasks`, which first waits until the marks of a photo are saved.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::exif::{self, XMP_NAME, date_from_days};
use crate::log;
use crate::marks::Marks;
use crate::xmp;

/// The kinds of photos NIPP opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Raw,
    Jpeg,
    Tiff,
    Png,
    Psd,
    WebP,
}

impl Form {
    /// By the ending of its name.
    pub fn of(path: &Path) -> Option<Form> {
        const ALL: [(&str, Form); 9] = [
            ("arw", Form::Raw),
            ("jpg", Form::Jpeg),
            ("jpeg", Form::Jpeg),
            ("tif", Form::Tiff),
            ("tiff", Form::Tiff),
            ("png", Form::Png),
            ("psd", Form::Psd),
            ("psb", Form::Psd),
            ("webp", Form::WebP),
        ];
        let ending = path.extension()?;
        ALL.iter().find(|(name, _)| ending.eq_ignore_ascii_case(name)).map(|(_, form)| *form)
    }

    pub fn name(self) -> &'static str {
        match self {
            Form::Raw => "ARW",
            Form::Jpeg => "JPEG",
            Form::Tiff => "TIFF",
            Form::Png => "PNG",
            Form::Psd => "PSD",
            Form::WebP => "WebP",
        }
    }

    /// Whether it is a finished picture without a small one in it.
    pub fn is_finished(self) -> bool {
        !matches!(self, Form::Raw | Form::Jpeg)
    }
}

/// The files a photo consists of.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoFiles {
    pub main: PathBuf,
    /// The JPEG taken together with a raw.
    pub jpeg: Option<PathBuf>,
}

pub fn is_jpeg(path: &Path) -> bool {
    Form::of(path) == Some(Form::Jpeg)
}

/// The `.xmp` file of a photo that isn't a JPEG. Lightroom and Capture One use the same name.
pub fn sidecar(raw: &Path) -> PathBuf {
    let (lower, upper) = (raw.with_extension("xmp"), raw.with_extension("XMP"));
    if !lower.exists() && upper.exists() { upper } else { lower }
}

impl PhotoFiles {
    /// All files on disk that belong to the photo, itself first.
    pub fn all(&self) -> Vec<PathBuf> {
        let mut files = vec![self.main.clone()];
        files.extend(self.jpeg.clone().filter(|p| p.exists()));
        if !is_jpeg(&self.main) {
            files.extend(Some(sidecar(&self.main)).filter(|p| p.exists()));
        }
        files
    }
}

/// Marks to save.
pub struct Job {
    pub id: usize,
    pub files: PhotoFiles,
    pub from: Marks,
    pub to: Marks,
}

/// A new name for a photo and all that belongs to it.
pub struct Move {
    pub id: usize,
    pub files: PhotoFiles,
    /// Without an ending. Those of the files stay.
    pub stem: String,
}

/// Marks that were saved, or why they weren't.
pub struct Done {
    pub id: usize,
    pub main: PathBuf,
    pub result: Result<Marks, String>,
}

/// Who follows the deleting or renaming of photos, and can end it.
pub trait Steps {
    fn is_stopped(&self) -> bool;
    fn begin(&self, id: usize);
    fn done(&self, id: usize, result: Result<(), String>);
}

pub struct Worker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    waiting: usize,
}

impl Worker {
    pub fn start(ctx: egui::Context) -> Worker {
        let (jobs, todo) = channel::<Job>();
        let (tell, done) = channel();
        thread::spawn(move || {
            for Job { id, files, from, to } in todo {
                let result = save(&files, &from, &to).map(|()| to);
                if tell.send(Done { id, main: files.main, result }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Worker { jobs, done, waiting: 0 }
    }

    pub fn send(&mut self, job: Job) {
        self.waiting += 1;
        let _ = self.jobs.send(job);
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.done.try_iter().collect();
        self.waiting -= done.len();
        done
    }

    pub fn is_busy(&self) -> bool {
        self.waiting > 0
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn save(files: &PhotoFiles, from: &Marks, to: &Marks) -> Result<(), String> {
    let mut targets = vec![files.main.clone()];
    targets.extend(files.jpeg.clone().filter(|p| p.exists()));
    for photo in targets {
        // without the photo there is nothing to save marks for, for example
        // when a memory card was taken out
        if !photo.exists() {
            return Err(format!("{} is not there anymore", file_name(&photo)));
        }
        let (target, result) = if is_jpeg(&photo) {
            (photo.clone(), save_in_jpeg(&photo, from, to))
        } else {
            let path = sidecar(&photo);
            let result = save_sidecar(&photo, &path, from, to);
            (path, result)
        };
        match result {
            Ok(true) => log::write(&format!("saved marks: {}", target.display())),
            Ok(false) => {}
            Err(why) => {
                log::write(&format!("ERROR saving marks: {}: {why}", target.display()));
                return Err(format!("{}: {why}", file_name(&target)));
            }
        }
    }
    Ok(())
}

/// Returns whether the file had to be changed.
fn save_sidecar(photo: &Path, path: &Path, from: &Marks, to: &Marks) -> Result<bool, String> {
    let old = match fs::read(path) {
        Ok(old) => Some(old),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    // a new file has to repeat the marks that are inside the photo, because
    // from then on it is the one that counts
    let inside = match old {
        None if Form::of(photo).is_some_and(Form::is_finished) => {
            xmp::update(None, &Marks::default(), from, &now())?.map(|(text, _)| text.into_bytes())
        }
        _ => None,
    };
    let old = old.or(inside);
    let Some((text, _)) = xmp::update(old.as_deref(), from, to, &now())? else { return Ok(false) };
    replace(path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(true)
}

fn save_in_jpeg(path: &Path, from: &Marks, to: &Marks) -> Result<bool, String> {
    let old = fs::read(path).map_err(|e| e.to_string())?;
    let Some(new) = change_jpeg(&old, from, to, &now())? else { return Ok(false) };
    replace_dated(path, &new).map_err(|e| e.to_string())?;
    Ok(true)
}

/// The JPEG with changed marks. The picture and all other data stay the same.
fn change_jpeg(jpeg: &[u8], from: &Marks, to: &Marks, now: &str) -> Result<Option<Vec<u8>>, String> {
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return Err("it is not a JPEG file".into());
    }
    let segments = exif::segments(jpeg);
    let old = segments.iter().find(|s| s.marker == 0xe1 && s.body(jpeg).starts_with(XMP_NAME));
    let packet = old.map(|s| &s.body(jpeg)[XMP_NAME.len()..]);
    let Some((mut text, _)) = xmp::update(packet, from, to, now)? else { return Ok(None) };
    if !text.contains("<?xpacket") {
        text = format!("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{text}<?xpacket end=\"w\"?>");
    }
    let size = 2 + XMP_NAME.len() + text.len();
    let Ok(size) = u16::try_from(size) else {
        return Err("it already holds more text than fits".into());
    };

    // a new packet goes after the camera's data, which has to come first
    let place = match old {
        Some(s) => s.start..s.end,
        None => {
            let first = segments
                .iter()
                .take_while(|s| s.marker == 0xe0 || (s.marker == 0xe1 && s.body(jpeg).starts_with(b"Exif\0")))
                .last()
                .map_or(2, |s| s.end);
            first..first
        }
    };
    let mut new = Vec::with_capacity(jpeg.len() + size as usize + 2);
    new.extend_from_slice(&jpeg[..place.start]);
    new.extend_from_slice(&[0xff, 0xe1]);
    new.extend_from_slice(&size.to_be_bytes());
    new.extend_from_slice(XMP_NAME);
    new.extend_from_slice(text.as_bytes());
    new.extend_from_slice(&jpeg[place.end..]);
    let change = new.len() as i64 - jpeg.len() as i64;
    fix_previews(&mut new, change, place.start);
    Ok(Some(new))
}

/// Cameras store previews after the picture and note where they are, counted
/// from that note (the MPF standard). `change` bytes were added at `at`.
fn fix_previews(jpeg: &mut [u8], change: i64, at: usize) {
    let note = exif::segments(jpeg)
        .into_iter()
        .find(|s| s.marker == 0xe2 && s.body(jpeg).starts_with(b"MPF\0"))
        .map(|s| s.start + 8..s.end);
    let Some(note) = note else { return };
    let shift = if at > note.start { change } else { 0 };
    let part = &mut jpeg[note];
    let big = part.starts_with(b"MM");
    let u16_at = |p: &[u8], i: usize| -> Option<u32> {
        let b: [u8; 2] = p.get(i..i + 2)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) } as u32)
    };
    let u32_at = |p: &[u8], i: usize| -> Option<u32> {
        let b: [u8; 4] = p.get(i..i + 4)?.try_into().ok()?;
        Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    };
    let list = (|| {
        let dir = u32_at(part, 4)? as usize;
        let entry =
            (0..u16_at(part, dir)? as usize).map(|i| dir + 2 + i * 12).find(|e| u16_at(part, *e) == Some(0xb002))?;
        Some((u32_at(part, entry + 8)? as usize, u32_at(part, entry + 4)? as usize / 16))
    })();
    let Some((list, count)) = list else { return };
    for i in 0..count {
        // the first is the picture itself: its size changed, the others moved
        let (field, change) = if i == 0 { (list + 4, change) } else { (list + i * 16 + 8, shift) };
        let Some(value) = u32_at(part, field).filter(|v| *v > 0) else { continue };
        let value = (value as i64 + change).clamp(0, u32::MAX as i64) as u32;
        part[field..field + 4].copy_from_slice(&if big { value.to_be_bytes() } else { value.to_le_bytes() });
    }
}

/// Writes a file so that either the old or the new version exists at any time.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_with(path, bytes, |_| {})
}

/// The same for a photo, which keeps the date it was created.
fn replace_dated(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let created = fs::metadata(path).and_then(|m| m.created());
    replace_with(path, bytes, |file| {
        if let Err(e) = created.and_then(|created| set_created(file, created)) {
            log::write(&format!("ERROR keeping the creation date of {}: {e}", path.display()));
        }
    })
}

#[cfg(windows)]
fn set_created(file: &File, created: SystemTime) -> io::Result<()> {
    use std::os::windows::fs::FileTimesExt;
    file.set_times(fs::FileTimes::new().set_created(created))
}

#[cfg(target_os = "macos")]
fn set_created(file: &File, created: SystemTime) -> io::Result<()> {
    use std::os::macos::fs::FileTimesExt;
    file.set_times(fs::FileTimes::new().set_created(created))
}

/// Elsewhere programs can't set it.
#[cfg(not(any(windows, target_os = "macos")))]
fn set_created(_: &File, _: SystemTime) -> io::Result<()> {
    Ok(())
}

fn replace_with(path: &Path, bytes: &[u8], finish: impl FnOnce(&File)) -> io::Result<()> {
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
    }
    let temporary = path.with_file_name(format!("{}.nipp-tmp", file_name(path)));
    let written = (|| {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        finish(&file);
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Whether another raw uses this `.xmp` file too.
pub fn is_shared(path: &Path, raw: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp")) && shares_sidecar(raw)
}

/// Deletes files of a photo with `remove`, for good or not.
pub fn delete(
    files: &[PathBuf],
    main: &Path,
    remove: &dyn Fn(&[PathBuf]) -> Result<(), String>,
) -> Result<(), String> {
    let files: Vec<PathBuf> = files.iter().filter(|path| !is_shared(path, main)).cloned().collect();
    let what = |why: &str| {
        let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        log::write(&format!("{why}: {}", names.join(", ")));
    };
    match remove(&files) {
        Ok(()) => what("deleted"),
        Err(why) => {
            what(&format!("ERROR deleting ({why})"));
            return Err(why);
        }
    }
    Ok(())
}

/// Deletes these files, not to the Recycle Bin.
pub fn remove_for_good(files: &[PathBuf]) -> Result<(), String> {
    for path in files {
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(format!("{}: {e}", file_name(path))),
            _ => {}
        }
    }
    Ok(())
}

/// Renames photos. A name may be one that another photo still has when that
/// one gets a new name as well, even if they swap. Returns the files of all
/// photos whose names changed, all of them unless told to stop.
pub fn rename(moves: &[Move], steps: &dyn Steps) -> Vec<(usize, PhotoFiles)> {
    type Place = (PathBuf, String);
    let folder = |m: &Move| m.files.main.parent().unwrap_or(Path::new("")).to_owned();
    let from = |m: &Move| -> Place { (folder(m), stem_of(&m.files.main).to_lowercase()) };
    let to = |m: &Move| -> Place { (folder(m), m.stem.to_lowercase()) };
    let mut waiting: HashMap<Place, usize> = moves.iter().enumerate().map(|(i, m)| (from(m), i)).collect();
    let mut now: Vec<PhotoFiles> = moves.iter().map(|m| m.files.clone()).collect();

    'all: for first in 0..moves.len() {
        if waiting.get(&from(&moves[first])) != Some(&first) {
            continue;
        }
        // the photo that has the name goes first, and so on
        let mut line = vec![first];
        waiting.remove(&from(&moves[first]));
        while let Some(next) = waiting.remove(&to(&moves[line[line.len() - 1]])) {
            line.push(next);
        }
        let start = from(&moves[first]);
        let last = &moves[line[line.len() - 1]];
        let is_circle = to(last) == start;
        if steps.is_stopped() {
            break;
        }
        if is_circle {
            // they go round in a circle, or only the letter case changes: the
            // first one steps aside
            let aside = format!("{} (renaming)", stem_of(&moves[first].files.main));
            match move_files(&now[first], &aside) {
                Ok(files) => now[first] = files,
                Err(why) => {
                    line.iter().for_each(|i| steps.done(moves[*i].id, Err(why.clone())));
                    continue;
                }
            }
        }
        for i in line.into_iter().rev() {
            // a circle can't stay half done, because one photo stands aside
            if !is_circle && steps.is_stopped() {
                break 'all;
            }
            steps.begin(moves[i].id);
            match move_files(&now[i], &moves[i].stem) {
                Ok(files) => {
                    let names = (moves[i].files.main.display(), file_name(&files.main));
                    log::write(&format!("renamed: {} > {}", names.0, names.1));
                    now[i] = files;
                    steps.done(moves[i].id, Ok(()));
                }
                Err(why) => {
                    steps.done(moves[i].id, Err(why));
                    // back from aside, if it was there
                    if now[i] != moves[i].files
                        && let Ok(files) = move_files(&now[i], &stem_of(&moves[i].files.main))
                    {
                        now[i] = files;
                    }
                }
            }
        }
    }
     moves.iter().zip(now).filter(|(m, now)| m.files != *now).map(|(m, now)| (m.id, now)).collect()
}

pub fn stem_of(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// The file with another name and the same ending.
fn with_stem(path: &Path, stem: &str) -> PathBuf {
    let ending = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    path.with_file_name(format!("{stem}{ending}"))
}

/// Renames all files of a photo or, when one can't be, none of them. Never
/// replaces another file.
fn move_files(files: &PhotoFiles, stem: &str) -> Result<PhotoFiles, String> {
    let name = file_name(&files.main);
    let all = files.all();
    let fail = |why: String| {
        log::write(&format!("ERROR renaming {} to {stem}: {why}", files.main.display()));
        Err(format!("{name}: {why}"))
    };
    if !files.main.exists() {
        return fail("it is not there anymore".into());
    }
    for path in &all {
        let target = with_stem(path, stem);
        if fs::symlink_metadata(&target).is_ok() {
            return fail(format!("there already is a file named {}", file_name(&target)));
        }
    }
    let mut done: Vec<(&Path, PathBuf)> = Vec::new();
    for path in &all {
        let target = with_stem(path, stem);
        // another raw with the same name goes on using the .xmp file
        let result = if is_shared(path, &files.main) { fs::copy(path, &target).map(|_| ()) } else { fs::rename(path, &target) };
        if let Err(e) = result {
            for (from, to) in done.iter().rev() {
                if let Err(e) = fs::rename(to, from) {
                    log::write(&format!("ERROR taking back the name of {}: {e}", to.display()));
                }
            }
            return fail(format!("{}: {e}", file_name(path)));
        }
        done.push((path, target));
    }
    Ok(PhotoFiles { main: with_stem(&files.main, stem), jpeg: files.jpeg.as_ref().map(|p| with_stem(p, stem)) })
}

fn shares_sidecar(raw: &Path) -> bool {
    const RAWS: [&str; 14] =
        ["arw", "dng", "cr2", "cr3", "nef", "raf", "rw2", "orf", "tif", "tiff", "png", "psd", "psb", "webp"];
    let own = raw.extension().unwrap_or_default().to_ascii_lowercase();
    RAWS.iter().filter(|e| own != **e).any(|e| raw.with_extension(e).exists())
}

/// The current time as XMP writes it.
pub fn now() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let ((y, m, d), s) = (date_from_days(secs / 86400), secs % 86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::{Flag, Tag};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nipp-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn marks_inside_a_finished_picture_go_on_in_its_xmp_file() {
        let dir = folder("finished");
        let files = PhotoFiles { main: dir.join("a.tif"), jpeg: None };
        fs::write(&files.main, b"x").unwrap();
        let read = || xmp::read(&fs::read(dir.join("a.xmp")).unwrap()).unwrap();
        // four stars are inside, and a color comes to it
        let inside = Marks { stars: 4, ..Marks::default() };
        let more = Marks { tag: Some(Tag::from_urgency(1).unwrap()), ..inside.clone() };
        save(&files, &inside, &more).unwrap();
        assert_eq!(read(), more);
        fs::remove_file(dir.join("a.xmp")).unwrap();
        save(&files, &inside, &Marks::default()).unwrap();
        assert_eq!(read(), Marks::default());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Notes what happened, and stops after so many photos were begun.
    #[derive(Default)]
    struct Notes {
        failed: std::cell::RefCell<Vec<String>>,
        begun: std::cell::Cell<usize>,
        last: Option<usize>,
    }

    impl Steps for Notes {
        fn is_stopped(&self) -> bool {
            self.last.is_some_and(|last| self.begun.get() >= last)
        }
        fn begin(&self, _: usize) {
            self.begun.set(self.begun.get() + 1);
        }
        fn done(&self, _: usize, result: Result<(), String>) {
            self.failed.borrow_mut().extend(result.err());
        }
    }

    fn rename_now(moves: Vec<Move>) -> (Vec<(usize, PhotoFiles)>, Vec<String>) {
        let notes = Notes::default();
        let changed = rename(&moves, &notes);
        (changed, notes.failed.into_inner())
    }

    fn delete_now(files: &PhotoFiles) {
        delete(&files.all(), &files.main, &remove_for_good).unwrap();
    }

    fn some_marks() -> Marks {
        Marks { flag: Some(Flag::Keep), stars: 4, tag: Some(Tag::Green), keywords: vec!["kart".into()] }
    }

    /// Camera data, a preview note, optionally marks, and a "picture" with a
    /// preview after it.
    fn jpeg(with_xmp: Option<&str>) -> Vec<u8> {
        let segment = |marker: u8, body: &[u8]| {
            let mut s = vec![0xff, marker];
            s.extend(((body.len() + 2) as u16).to_be_bytes());
            s.extend(body);
            s
        };
        let mut out = vec![0xff, 0xd8];
        out.extend(segment(0xe1, b"Exif\0\0data"));
        let note_at = out.len() + 8;
        let xmp = with_xmp.map(|x| segment(0xe1, &[XMP_NAME, x.as_bytes()].concat())).unwrap_or_default();
        let after = xmp.len() + 4 + 6; // start of picture, "pixels"
        let mut note = b"MPF\0II*\0\x08\0\0\0\x01\0".to_vec();
        note.extend([0x02, 0xb0, 7, 0]); // the list of pictures
        note.extend(32u32.to_le_bytes());
        note.extend(26u32.to_le_bytes());
        note.extend([0; 4]);
        let main_len = note_at + 26 + 32 + after;
        for (len, offset) in [(main_len as u32, 0), (7, (main_len - note_at) as u32)] {
            note.extend([0; 4]);
            note.extend(len.to_le_bytes());
            note.extend(offset.to_le_bytes());
            note.extend([0; 4]);
        }
        out.extend(segment(0xe2, &note));
        out.extend(xmp);
        out.extend(segment(0xda, b""));
        out.extend(b"pixels");
        assert_eq!(out.len(), main_len);
        out.extend(b"preview");
        out
    }

    fn noted_preview(jpeg: &[u8]) -> &[u8] {
        let s = exif::segments(jpeg).into_iter().find(|s| s.marker == 0xe2).unwrap();
        let base = s.start + 8;
        let n = |at: usize| u32::from_le_bytes(jpeg[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(n(base + 26 + 4) + 7, jpeg.len(), "size of the main picture");
        let start = base + n(base + 26 + 16 + 8);
        &jpeg[start..start + n(base + 26 + 16 + 4)]
    }

    #[test]
    fn marks_in_a_jpeg_keep_picture_and_previews() {
        let older = "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description/></rdf:RDF>";
        for start in [jpeg(None), jpeg(Some(older))] {
            assert_eq!(noted_preview(&start), b"preview");
            let first = change_jpeg(&start, &Marks::default(), &some_marks(), "now").unwrap().unwrap();
            let last = change_jpeg(&first, &some_marks(), &Marks::default(), "now").unwrap().unwrap();
            for (new, marks) in [(&first, some_marks()), (&last, Marks::default())] {
                assert_eq!(noted_preview(new), b"preview");
                assert!(new.ends_with(b"pixelspreview"));
                let parts = exif::segments(new);
                let xmp: Vec<_> = parts.iter().filter(|s| s.body(new).starts_with(XMP_NAME)).collect();
                assert_eq!(xmp.len(), 1);
                assert_eq!(xmp::read(&xmp[0].body(new)[XMP_NAME.len()..]).unwrap(), marks);
                assert!(parts[0].body(new).starts_with(b"Exif"));
            }
        }
    }

    #[test]
    fn raws_are_never_written() {
        let dir = folder("raw");
        let files = PhotoFiles { main: dir.join("a.ARW"), jpeg: None };
        fs::write(&files.main, b"raw data").unwrap();
        save(&files, &Marks::default(), &some_marks()).unwrap();
        assert_eq!(fs::read(&files.main).unwrap(), b"raw data");
        assert_eq!(xmp::read(&fs::read(dir.join("a.xmp")).unwrap()).unwrap(), some_marks());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2); // no leftovers
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_sidecar_is_left_alone() {
        let dir = folder("damaged");
        let files = PhotoFiles { main: dir.join("a.ARW"), jpeg: None };
        fs::write(&files.main, b"raw data").unwrap();
        fs::write(dir.join("a.xmp"), b"<x:xmpmeta ...").unwrap();
        assert!(save(&files, &Marks::default(), &some_marks()).is_err());
        assert_eq!(fs::read(dir.join("a.xmp")).unwrap(), b"<x:xmpmeta ...");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Names and contents of the files in a folder.
    fn listing(dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
        let mut all: Vec<String> =
            entries.map(|p| format!("{}={}", file_name(&p), fs::read_to_string(&p).unwrap())).collect();
        all.sort();
        all
    }

    /// Each file holds its first name.
    fn fill(dir: &Path, names: &[&str]) {
        for name in names {
            fs::write(dir.join(name), name).unwrap();
        }
    }

    fn moving(dir: &Path, moves: &[(&str, &str)]) -> Vec<Move> {
        let files = |name: &str| {
            let main = dir.join(name);
            let jpeg = Some(main.with_extension("JPG")).filter(|p| *p != main && p.exists());
            PhotoFiles { main, jpeg }
        };
        moves.iter().enumerate().map(|(id, (from, to))| Move { id, files: files(from), stem: (*to).into() }).collect()
    }

    #[test]
    fn renaming_takes_along_what_belongs_to_the_photo() {
        let dir = folder("rename");
        fill(&dir, &["a.ARW", "a.JPG", "a.xmp", "b.arw", "b.dng", "b.xmp", "c.JPG", "a.txt"]);
        let (changed, failed) = rename_now(moving(&dir, &[("a.ARW", "x.1"), ("b.arw", "y"), ("c.JPG", "z")]));
        assert!(failed.is_empty(), "{failed:?}");
        let x = PhotoFiles { main: dir.join("x.1.ARW"), jpeg: Some(dir.join("x.1.JPG")) };
        assert_eq!((changed.len(), &changed[0]), (3, &(0, x)));
        // the other raw named b keeps its .xmp file
        let left = ["a.txt=a.txt", "b.dng=b.dng", "b.xmp=b.xmp", "x.1.ARW=a.ARW", "x.1.JPG=a.JPG", "x.1.xmp=a.xmp"];
        let all: Vec<&str> = left.into_iter().chain(["y.arw=b.arw", "y.xmp=b.xmp", "z.JPG=c.JPG"]).collect();
        assert_eq!(listing(&dir), all);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn photos_can_take_over_each_others_names() {
        let dir = folder("swap");
        fill(&dir, &["a.ARW", "a.xmp", "b.ARW", "c.ARW", "1.ARW", "2.ARW", "3.ARW", "d.ARW"]);
        // a circle, a line, and a change of letter case
        let moves = [("a.ARW", "b"), ("b.ARW", "c"), ("c.ARW", "a"), ("1.ARW", "2"), ("2.ARW", "3"), ("3.ARW", "4")];
        let (changed, failed) = rename_now(moving(&dir, &[&moves[..], &[("d.ARW", "D")]].concat()));
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(changed.len(), 7);
        let all = ["2.ARW=1.ARW", "3.ARW=2.ARW", "4.ARW=3.ARW", "D.ARW=d.ARW", "a.ARW=c.ARW", "b.ARW=a.ARW"];
        assert_eq!(listing(&dir), [&all[..], &["b.xmp=a.xmp", "c.ARW=b.ARW"]].concat());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn renaming_never_replaces_a_file() {
        let dir = folder("taken");
        fill(&dir, &["a.ARW", "a.xmp", "b.xmp", "c.ARW", "d.ARW", "e.ARW"]);
        let before = listing(&dir);
        // a lost .xmp file is in the way of the first, and c waits for d
        let (changed, failed) =
            rename_now(moving(&dir, &[("a.ARW", "b"), ("c.ARW", "d"), ("d.ARW", "e"), ("gone.ARW", "f")]));
        assert_eq!((changed.len(), failed.len()), (0, 4), "{failed:?}");
        assert_eq!(listing(&dir), before);
        assert!(failed[0].contains("there already is a file named b.xmp"));

        // in a circle where one can't go on, nothing gets lost
        fill(&dir, &["d.JPG"]);
        let (changed, failed) = rename_now(moving(&dir, &[("a.ARW", "c"), ("c.ARW", "a")]));
        assert_eq!((changed.len(), failed.len()), (2, 0));
        assert_eq!(listing(&dir).len(), before.len() + 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_takes_only_what_belongs_to_the_photo() {
        let dir = folder("delete");
        for name in ["a.ARW", "a.JPG", "a.xmp", "b.ARW", "b.xmp", "b.dng", "ab.ARW", "a.txt"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        delete_now(&PhotoFiles { main: dir.join("a.ARW"), jpeg: Some(dir.join("a.JPG")) });
        delete_now(&PhotoFiles { main: dir.join("b.ARW"), jpeg: None });
        let mut left: Vec<String> =
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["a.txt", "ab.ARW", "b.dng", "b.xmp"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_leaves_the_other_photos_as_they_are() {
        let dir = folder("cancel");
        for name in ["a.ARW", "b.ARW", "c.ARW", "d.ARW", "x.ARW", "y.ARW", "y.xmp"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let text = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
        // each takes the name of the next one, so the last goes first
        let notes = Notes { last: Some(2), ..Default::default() };
        let moves = [("a.ARW", "b"), ("b.ARW", "c"), ("c.ARW", "d"), ("d.ARW", "e")];
        let changed: Vec<usize> = rename(&moving(&dir, &moves), &notes).into_iter().map(|(i, _)| i).collect();
        assert_eq!((changed, notes.failed.borrow().len()), (vec![2, 3], 0));
        let now = [text("a.ARW"), text("b.ARW"), text("c.ARW"), text("d.ARW"), text("e.ARW")];
        assert_eq!(now, ["a.ARW", "b.ARW", "", "c.ARW", "d.ARW"]);

        // two that swap are finished, the one after them is not begun
        let notes = Notes { last: Some(1), ..Default::default() };
        let changed = rename(&moving(&dir, &[("x.ARW", "y"), ("y.ARW", "x"), ("a.ARW", "z")]), &notes);
        assert_eq!(changed.len(), 2);
        assert_eq!([text("x.ARW"), text("y.ARW"), text("x.xmp"), text("z.ARW")], ["y.ARW", "x.ARW", "y.xmp", ""]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn saving_marks_keeps_the_creation_date() {
        use std::os::windows::fs::FileTimesExt;
        let dir = folder("created");
        let path = dir.join("a.JPG");
        fs::write(&path, jpeg(None)).unwrap();
        let long_ago = UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        let file = File::options().write(true).open(&path).unwrap();
        file.set_times(fs::FileTimes::new().set_created(long_ago)).unwrap();
        drop(file);
        if fs::metadata(&path).unwrap().created().unwrap() != long_ago {
            return; // Wine and some disks can't store it
        }
        assert!(save_in_jpeg(&path, &Marks::default(), &some_marks()).unwrap());
        assert_eq!(fs::metadata(&path).unwrap().created().unwrap(), long_ago);
        fs::remove_dir_all(dir).unwrap();
    }
}
