//! Copies photos so that a copy is either whole or not there at all.
//!
//! One thread reads, and is a photo ahead at most. Another writes, to all
//! places at once, and reads each copy back from the drive itself to compare
//! checksums. Files are written under another name first. The original is
//! read once.

use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread;

use crate::files::file_name;
use crate::hash::Checksum;
use crate::log;

const BLOCK: usize = 4 << 20;
/// Blocks that wait to be written, 128 MB.
const AHEAD: usize = 32;

/// All files of a photo, and where each goes.
#[derive(Clone, Debug, Default)]
pub struct Parcel {
    pub files: Vec<PathBuf>,
    /// For every place, the new path of each file.
    pub places: Vec<Vec<PathBuf>>,
    /// Whether files that are there already may be replaced.
    pub replace: bool,
}

/// Who follows the copying, and can hold it up.
pub trait Watch: Sync {
    /// Before each photo. Waits while paused. `false` ends it all.
    fn may_go_on(&self) -> bool;
    fn begin(&self, photo: usize);
    /// So many more bytes of the photo are written.
    fn wrote(&self, bytes: u64);
    fn checked(&self, bytes: u64);
    /// All of it is written and now gets compared.
    fn checks(&self);
    fn done(&self, photo: usize, result: Result<Vec<u64>, String>);
    /// After something went wrong. If a drive was taken out, waits until it
    /// is back. Returns whether to try the photo again.
    fn is_back(&self, parcel: &Parcel) -> bool;
}

enum News {
    Photo(usize, Parcel),
    File(Metadata),
    Block(Vec<u8>),
    /// The checksum of the file.
    End(u64),
    Failed(String),
}

/// Copies these photos one after the other. `parcel` tells what belongs to a
/// photo when its turn comes. `finish` gets the photo once its copies are
/// there, and can still fail.
pub fn copy_all(
    photos: &[usize],
    check: bool,
    parcel: &(dyn Fn(usize) -> Parcel + Sync),
    finish: &dyn Fn(usize, &Parcel) -> Result<(), String>,
    watch: &dyn Watch,
) {
    let mut from = 0;
    while from < photos.len() {
        let again = thread::scope(|scope| {
            let (tell, news) = sync_channel(AHEAD);
            let (give_back, spare) = channel();
            let rest = &photos[from..];
            scope.spawn(move || read_all(rest, parcel, &tell, &spare));
            // when this returns, `news` is gone and the reader stops
            write_all(rest, check, finish, watch, news, give_back)
        });
        match again {
            Some(done) => from += done,
            None => return,
        }
    }
}

fn read_all(
    photos: &[usize],
    parcel: &(dyn Fn(usize) -> Parcel + Sync),
    tell: &SyncSender<News>,
    spare: &Receiver<Vec<u8>>,
) {
    for photo in photos {
        let parcel = parcel(*photo);
        let files = parcel.files.clone();
        if tell.send(News::Photo(*photo, parcel)).is_err() {
            return;
        }
        for path in files {
            match read_file(&path, tell, spare) {
                Ok(true) => {}
                Ok(false) => return, // nobody listens anymore
                Err(e) => {
                    let why = format!("{}: {}", file_name(&path), in_words(&e));
                    if tell.send(News::Failed(why)).is_err() {
                        return;
                    }
                    break;
                }
            }
        }
    }
}

fn read_file(path: &Path, tell: &SyncSender<News>, spare: &Receiver<Vec<u8>>) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let about = file.metadata()?;
    let len = about.len();
    if tell.send(News::File(about)).is_err() {
        return Ok(false);
    }
    let mut sum = Checksum::default();
    let mut read = 0;
    loop {
        let mut block = spare.try_recv().unwrap_or_else(|_| vec![0; BLOCK]);
        block.resize(BLOCK, 0);
        let mut filled = 0;
        while filled < BLOCK {
            match file.read(&mut block[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        if filled == 0 {
            break;
        }
        block.truncate(filled);
        sum.add(&block);
        read += filled as u64;
        if tell.send(News::Block(block)).is_err() {
            return Ok(false);
        }
        if filled < BLOCK {
            break;
        }
    }
    if read != len {
        return Err(io::Error::new(ErrorKind::UnexpectedEof, "it ended too early"));
    }
    Ok(tell.send(News::End(sum.finish())).is_ok())
}

/// Returns how many photos are finished when it has to start again after
/// them, or `None` when it is over.
fn write_all(
    photos: &[usize],
    check: bool,
    finish: &dyn Fn(usize, &Parcel) -> Result<(), String>,
    watch: &dyn Watch,
    news: Receiver<News>,
    give_back: Sender<Vec<u8>>,
) -> Option<usize> {
    for (nth, photo) in photos.iter().enumerate() {
        if !watch.may_go_on() {
            return None;
        }
        // what is left of one that failed
        let parcel = loop {
            match news.recv().ok()? {
                News::Photo(id, parcel) if id == *photo => break parcel,
                _ => {}
            }
        };
        watch.begin(*photo);
        let mut open = Unfinished { made: Vec::new(), is_there: false };
        let result = write_photo(&parcel, check, watch, &news, &give_back, &mut open)
            .and_then(|sums| put_in_place(&parcel, &mut open).map(|()| sums))
            .and_then(|sums| finish(*photo, &parcel).map(|()| sums));
        drop(open);
        match result {
            Err(_) if watch.is_back(&parcel) => return Some(nth),
            result => watch.done(*photo, result),
        }
    }
    None
}

/// Files under their first names. Those that stay so are deleted.
struct Unfinished {
    made: Vec<PathBuf>,
    /// Whether all copies were there from an earlier try.
    is_there: bool,
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        for path in &self.made {
            let _ = fs::remove_file(path);
        }
    }
}

fn first_name(target: &Path) -> PathBuf {
    target.with_file_name(format!("{}.nipp-tmp", file_name(target)))
}

fn write_photo(
    parcel: &Parcel,
    check: bool,
    watch: &dyn Watch,
    news: &Receiver<News>,
    give_back: &Sender<Vec<u8>>,
    open: &mut Unfinished,
) -> Result<Vec<u64>, String> {
    if !parcel.replace && is_there(parcel) {
        open.is_there = true;
        return compare_photo(parcel, watch, news, give_back);
    }
    for target in parcel.places.iter().flatten() {
        let folder = target.parent().unwrap_or(Path::new(""));
        fs::create_dir_all(folder).map_err(|e| format!("{}: {}", folder.display(), in_words(&e)))?;
        if !parcel.replace && fs::symlink_metadata(target).is_ok() {
            return Err(taken(target));
        }
    }
    let mut sums = Vec::new();
    let mut sizes = Vec::new();
    for nth in 0..parcel.files.len() {
        let targets: Vec<&PathBuf> = parcel.places.iter().map(|place| &place[nth]).collect();
        let mut outs: Vec<(File, &Path)> = Vec::new();
        let mut about = None;
        let say = |target: &Path, e: &io::Error| format!("{}: {}", target.display(), in_words(e));
        loop {
            match news.recv().map_err(|_| "it could not be read".to_owned())? {
                News::File(found) => {
                    for target in &targets {
                        let path = first_name(target);
                        let file = File::create(&path).map_err(|e| say(target, &e))?;
                        open.made.push(path);
                        // its place on the drive at once, in one piece
                        file.set_len(found.len()).map_err(|e| say(target, &e))?;
                        outs.push((file, target));
                    }
                    about = Some(found);
                }
                News::Block(block) => {
                    at_once(&mut outs, |(file, target)| file.write_all(&block).map_err(|e| say(target, &e)))?;
                    watch.wrote(block.len() as u64);
                    let _ = give_back.send(block);
                }
                News::End(sum) => {
                    let about = about.take().ok_or("it could not be read")?;
                    at_once(&mut outs, |(file, target)| {
                        file.sync_all().map_err(|e| say(target, &e))?;
                        if let Err(e) = keep_dates(file, &about) {
                            log::write(&format!("ERROR keeping the dates of {}: {e}", target.display()));
                        }
                        Ok(())
                    })?;
                    sums.push(sum);
                    sizes.push(about.len());
                    break;
                }
                News::Failed(why) => return Err(why),
                News::Photo(..) => return Err("it could not be read".to_owned()),
            }
        }
    }
    if check {
        watch.checks();
        let mut places: Vec<&Vec<PathBuf>> = parcel.places.iter().collect();
        let many = places.len() as u64;
        at_once(&mut places, |place| {
            for ((target, sum), size) in place.iter().zip(&sums).zip(&sizes) {
                let found = checksum_from_disk(&first_name(target), *size, |bytes| watch.checked(bytes / many))
                    .map_err(|e| format!("{}: {}", target.display(), in_words(&e)))?;
                if found != *sum {
                    log::write(&format!("ERROR {} differs: {found:016x}, not {sum:016x}", target.display()));
                    return Err("The copy did not match the original".to_owned());
                }
            }
            Ok(())
        })?;
    }
    Ok(sums)
}

/// Whether all copies seem to be there, as after a move that could not delete
/// the originals.
fn is_there(parcel: &Parcel) -> bool {
    let size = |path: &PathBuf| fs::metadata(path).ok().filter(Metadata::is_file).map(|m| m.len());
    parcel.places.iter().all(|place| {
        parcel.files.iter().zip(place).all(|(file, target)| size(target).is_some_and(|s| size(file) == Some(s)))
    })
}

/// Reads a photo and the copies that are there. They have to be the same.
fn compare_photo(
    parcel: &Parcel,
    watch: &dyn Watch,
    news: &Receiver<News>,
    give_back: &Sender<Vec<u8>>,
) -> Result<Vec<u64>, String> {
    let mut sums = Vec::new();
    for nth in 0..parcel.files.len() {
        let mut size = 0;
        let sum = loop {
            match news.recv().map_err(|_| "it could not be read".to_owned())? {
                News::File(about) => size = about.len(),
                News::Block(block) => {
                    watch.wrote(block.len() as u64);
                    let _ = give_back.send(block);
                }
                News::End(sum) => break sum,
                News::Failed(why) => return Err(why),
                News::Photo(..) => return Err("it could not be read".to_owned()),
            }
        };
        for place in &parcel.places {
            let found = checksum_from_disk(&place[nth], size, |_| {});
            if !found.is_ok_and(|found| found == sum) {
                return Err(taken(&place[nth]));
            }
        }
        sums.push(sum);
    }
    Ok(sums)
}

/// Does the same with each, side by side.
fn at_once<T: Send>(items: &mut [T], work: impl Fn(&mut T) -> Result<(), String> + Sync) -> Result<(), String> {
    if let [one] = items {
        return work(one);
    }
    thread::scope(|scope| {
        let running: Vec<_> = items.iter_mut().map(|item| scope.spawn(|| work(item))).collect();
        let results: Vec<_> = running.into_iter().map(|t| t.join()).collect();
        results.into_iter().try_for_each(|r| r.unwrap_or_else(|_| Err("it could not be written".to_owned())))
    })
}

/// Gives all files of a photo their names. If one can't have it, none do.
fn put_in_place(parcel: &Parcel, open: &mut Unfinished) -> Result<(), String> {
    if open.is_there {
        return Ok(());
    }
    let mut done: Vec<(&PathBuf, Option<PathBuf>)> = Vec::new();
    let mut failed = None;
    for target in parcel.places.iter().flatten() {
        let mut old = None;
        let result = if fs::symlink_metadata(target).is_err() {
            fs::rename(first_name(target), target)
        } else if parcel.replace {
            let aside = target.with_file_name(format!("{}.nipp-old", file_name(target)));
            fs::rename(target, &aside).and_then(|()| {
                let result = fs::rename(first_name(target), target);
                match &result {
                    Ok(()) => old = Some(aside),
                    Err(_) => _ = fs::rename(&aside, target),
                }
                result
            })
        } else {
            failed = Some(taken(target));
            break;
        };
        match result {
            Ok(()) => done.push((target, old)),
            Err(e) => {
                failed = Some(format!("{}: {}", target.display(), in_words(&e)));
                break;
            }
        }
    }
    if let Some(why) = failed {
        for (target, old) in done {
            let _ = fs::remove_file(target);
            if let Some(old) = old {
                let _ = fs::rename(old, target);
            }
        }
        return Err(why);
    }
    open.made.clear();
    for (target, old) in done {
        if let Some(old) = old {
            log::write(&format!("replaced: {}", target.display()));
            if let Err(e) = fs::remove_file(&old) {
                log::write(&format!("ERROR deleting {}: {e}", old.display()));
            }
        }
    }
    Ok(())
}

/// Moves the files of a photo within a drive, all or none.
pub fn move_within(parcel: &Parcel, shared: &dyn Fn(&Path) -> bool) -> io::Result<()> {
    let Some(place) = parcel.places.first() else { return Ok(()) };
    for target in place {
        fs::create_dir_all(target.parent().unwrap_or(Path::new("")))?;
        if !parcel.replace && fs::symlink_metadata(target).is_ok() {
            return Err(io::Error::new(ErrorKind::AlreadyExists, taken(target)));
        }
    }
    let mut done: Vec<(&PathBuf, &PathBuf)> = Vec::new();
    for (from, to) in parcel.files.iter().zip(place) {
        let result = if shared(from) { fs::copy(from, to).map(|_| ()) } else { fs::rename(from, to) };
        if let Err(e) = result {
            for (from, to) in done.iter().rev() {
                if let Err(e) = fs::rename(to, from) {
                    log::write(&format!("ERROR moving {} back: {e}", to.display()));
                }
            }
            return Err(e);
        }
        done.push((from, to));
    }
    Ok(())
}

fn taken(target: &Path) -> String {
    format!("there already is a file named {}", file_name(target))
}

pub fn in_words(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::StorageFull => "the drive is full".to_owned(),
        ErrorKind::NotFound => "it is not there anymore".to_owned(),
        ErrorKind::PermissionDenied if cfg!(target_os = "macos") => {
            "macOS doesn't allow it. See System Settings, Privacy & Security, Files and Folders".to_owned()
        }
        ErrorKind::PermissionDenied => "Windows doesn't allow it".to_owned(),
        _ => e.to_string(),
    }
}

/// A copy keeps the dates of its original.
fn keep_dates(file: &File, about: &Metadata) -> io::Result<()> {
    let mut times = FileTimes::new().set_modified(about.modified()?);
    if let Ok(accessed) = about.accessed() {
        times = times.set_accessed(accessed);
    }
    #[cfg(windows)]
    if let Ok(created) = about.created() {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(created);
    }
    #[cfg(target_os = "macos")]
    if let Ok(created) = about.created() {
        use std::os::macos::fs::FileTimesExt;
        times = times.set_created(created);
    }
    file.set_times(times)
}

/// Reads a file from the drive, not from what the system still has in memory.
fn checksum_from_disk(path: &Path, len: u64, step: impl Fn(u64)) -> io::Result<u64> {
    const PAGE: usize = 4096;
    let mut file = open_uncached(path)?;
    let mut room = vec![0u8; BLOCK + PAGE];
    // reading past the system's memory needs an even address and size
    let start = room.as_ptr().align_offset(PAGE);
    let block = &mut room[start..start + BLOCK];
    let mut sum = Checksum::default();
    let mut read = 0;
    while read < len {
        let n = match file.read(block) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        sum.add(&block[..n]);
        read += n as u64;
        step(n as u64);
    }
    if read != len {
        return Err(io::Error::new(ErrorKind::UnexpectedEof, "the copy is too short"));
    }
    Ok(sum.finish())
}

#[cfg(windows)]
fn open_uncached(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const NO_BUFFERING: u32 = 0x2000_0000;
    const SEQUENTIAL: u32 = 0x0800_0000;
    let open = |flags| OpenOptions::new().read(true).custom_flags(flags).open(path);
    // some network drives don't know it
    open(NO_BUFFERING | SEQUENTIAL).or_else(|_| open(SEQUENTIAL))
}

#[cfg(not(windows))]
fn open_uncached(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).open(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn posix_fadvise(file: i32, from: i64, len: i64, advice: i32) -> i32;
        }
        const DONT_NEED: i32 = 4;
        // SAFETY: the file is open through the call
        unsafe { posix_fadvise(file.as_raw_fd(), 0, 0, DONT_NEED) };
    }
    #[cfg(target_os = "macos")]
    forget(&file);
    Ok(file)
}

/// Has macOS drop what it still has of a file in memory, and read it from the
/// drive from now on.
#[cfg(target_os = "macos")]
fn forget(file: &File) {
    use std::ffi::c_void;
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn fcntl(file: i32, what: i32, ...) -> i32;
        fn mmap(at: *mut c_void, len: usize, may: i32, how: i32, file: i32, from: i64) -> *mut c_void;
        fn msync(at: *mut c_void, len: usize, how: i32) -> i32;
        fn munmap(at: *mut c_void, len: usize) -> i32;
    }
    const NO_CACHE: i32 = 48;
    const READ: i32 = 1;
    const SHARED: i32 = 1;
    const INVALIDATE: i32 = 2;
    let len = file.metadata().map_or(0, |m| m.len()) as usize;
    // SAFETY: the file is open through the calls, and nothing uses the map
    unsafe {
        fcntl(file.as_raw_fd(), NO_CACHE, 1i32);
        if len > 0 {
            let map = mmap(std::ptr::null_mut(), len, READ, SHARED, file.as_raw_fd(), 0);
            if map as isize != -1 {
                msync(map, len, INVALIDATE);
                munmap(map, len);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// How much of a file macOS has in memory, before and after.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_copy_is_read_back_from_the_drive() {
        use std::ffi::c_void;
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn mmap(at: *mut c_void, len: usize, may: i32, how: i32, file: i32, from: i64) -> *mut c_void;
            fn munmap(at: *mut c_void, len: usize) -> i32;
            fn mincore(at: *const c_void, len: usize, out: *mut u8) -> i32;
        }
        const LEN: usize = 24 << 20;
        let path = std::env::temp_dir().join(format!("nipp-uncached-{}", std::process::id()));
        fs::write(&path, vec![7u8; LEN]).unwrap();
        let file = File::open(&path).unwrap();
        file.sync_all().unwrap();
        let in_memory = || {
            let mut pages = vec![0u8; LEN / 4096];
            unsafe {
                let map = mmap(std::ptr::null_mut(), LEN, 1, 1, file.as_raw_fd(), 0);
                assert_eq!(mincore(map, LEN, pages.as_mut_ptr()), 0);
                munmap(map, LEN);
            }
            pages.iter().filter(|p| **p & 1 == 1).count()
        };
        let before = in_memory();
        super::forget(&file);
        let after = in_memory();
        fs::remove_file(&path).unwrap();
        println!("in memory: {before} pages, then {after}");
        assert!(before > 100 && after < before / 10, "{before} then {after}");
    }

    #[derive(Default)]
    struct Notes {
        wrote: AtomicU64,
        checked: AtomicU64,
        results: RefCell<Vec<(usize, Result<Vec<u64>, String>)>>,
        stop_after: Cell<Option<usize>>,
        /// Puts a file back that was missing.
        repair: RefCell<Option<(PathBuf, Vec<u8>)>>,
    }

    // the tests look at them from one thread only
    unsafe impl Sync for Notes {}

    impl Watch for Notes {
        fn may_go_on(&self) -> bool {
            self.stop_after.get().is_none_or(|n| self.results.borrow().len() < n)
        }
        fn begin(&self, _: usize) {}
        fn wrote(&self, bytes: u64) {
            self.wrote.fetch_add(bytes, Ordering::Relaxed);
        }
        fn checked(&self, bytes: u64) {
            self.checked.fetch_add(bytes, Ordering::Relaxed);
        }
        fn checks(&self) {}
        fn done(&self, photo: usize, result: Result<Vec<u64>, String>) {
            self.results.borrow_mut().push((photo, result));
        }
        fn is_back(&self, _: &Parcel) -> bool {
            let Some((path, bytes)) = self.repair.borrow_mut().take() else { return false };
            fs::write(path, bytes).unwrap();
            true
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nipp-test-{}-copy-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("from")).unwrap();
        dir
    }

    fn bytes(len: usize, seed: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 + i / 253 + seed) as u8).collect()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).into_iter().flatten().map(|e| file_name(&e.unwrap().path())).collect();
        names.sort();
        names
    }

    fn parcel(dir: &Path, name: &str, places: &[&str]) -> Parcel {
        let target = |place: &&str| vec![dir.join(place).join(name)];
        Parcel {
            files: vec![dir.join("from").join(name)],
            places: places.iter().map(target).collect(),
            replace: false,
        }
    }

    #[test]
    fn copies_are_whole_checked_and_keep_their_dates() {
        let dir = folder("whole");
        let sizes = [BLOCK * 2 + 77, 0, BLOCK, 12_345];
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        for (i, size) in sizes.iter().enumerate() {
            let path = dir.join(format!("from/{i}.ARW"));
            fs::write(&path, bytes(*size, i)).unwrap();
            File::options().write(true).open(path).unwrap().set_modified(long_ago).unwrap();
        }
        let notes = Notes::default();
        let all = |i: usize| parcel(&dir, &format!("{i}.ARW"), &["a/b", "c"]);
        copy_all(&[0, 1, 2, 3], true, &all, &|_, _| Ok(()), &notes);
        for (i, size) in sizes.iter().enumerate() {
            for place in ["a/b", "c"] {
                let path = dir.join(place).join(format!("{i}.ARW"));
                assert_eq!(fs::read(&path).unwrap(), bytes(*size, i));
                assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), long_ago);
            }
        }
        assert_eq!(names(&dir.join("c")), ["0.ARW", "1.ARW", "2.ARW", "3.ARW"]);
        let total = sizes.iter().sum::<usize>() as u64;
        assert_eq!((notes.wrote.into_inner(), notes.checked.into_inner() / 4), (total, total / 4));
        assert!(notes.results.borrow().iter().all(|(_, r)| r.is_ok()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_is_replaced_and_no_half_photo_stays() {
        let dir = folder("taken");
        for name in ["0.ARW", "0.JPG", "1.ARW", "2.ARW"] {
            fs::write(dir.join("from").join(name), bytes(BLOCK + 9, 1)).unwrap();
        }
        fs::create_dir_all(dir.join("to")).unwrap();
        fs::write(dir.join("to/0.JPG"), b"other").unwrap();
        let of = |i: usize| {
            let mut p = parcel(&dir, &format!("{i}.ARW"), &["to"]);
            if i == 0 {
                p.files.push(dir.join("from/0.JPG"));
                p.places[0].push(dir.join("to/0.JPG"));
            }
            p
        };
        let notes = Notes::default();
        copy_all(&[0, 7, 1, 2], true, &of, &|_, _| Ok(()), &notes);
        let failed: Vec<usize> = notes.results.borrow().iter().filter(|(_, r)| r.is_err()).map(|(i, _)| *i).collect();
        assert_eq!(failed, [0, 7]);
        assert_eq!(names(&dir.join("to")), ["0.JPG", "1.ARW", "2.ARW"]);
        assert_eq!(fs::read(dir.join("to/0.JPG")).unwrap(), b"other");

        // only when that was chosen
        let notes = Notes::default();
        copy_all(&[0], true, &|i| Parcel { replace: true, ..of(i) }, &|_, _| Ok(()), &notes);
        assert_eq!(names(&dir.join("to")), ["0.ARW", "0.JPG", "1.ARW", "2.ARW"]);
        assert_eq!(fs::read(dir.join("to/0.JPG")).unwrap().len(), BLOCK + 9);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copies_of_an_earlier_try_are_compared() {
        let dir = folder("earlier");
        fs::create_dir_all(dir.join("to")).unwrap();
        for name in ["0.ARW", "1.ARW"] {
            fs::write(dir.join("from").join(name), bytes(BLOCK + 9, 1)).unwrap();
        }
        fs::write(dir.join("to/0.ARW"), bytes(BLOCK + 9, 1)).unwrap();
        fs::write(dir.join("to/1.ARW"), bytes(BLOCK + 9, 2)).unwrap(); // as big, but another photo
        let notes = Notes::default();
        copy_all(&[0, 1], false, &|i| parcel(&dir, &format!("{i}.ARW"), &["to"]), &|_, _| Ok(()), &notes);
        assert_eq!(notes.results.borrow().iter().map(|(_, r)| r.is_ok()).collect::<Vec<_>>(), [true, false]);
        assert_eq!(fs::read(dir.join("to/1.ARW")).unwrap(), bytes(BLOCK + 9, 2));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn it_stops_between_photos_and_goes_on_when_the_card_is_back() {
        let dir = folder("back");
        for name in ["0.ARW", "2.ARW", "3.ARW"] {
            fs::write(dir.join("from").join(name), bytes(BLOCK * 3, 5)).unwrap();
        }
        let notes = Notes::default();
        notes.repair.replace(Some((dir.join("from/1.ARW"), bytes(99, 9))));
        notes.stop_after.set(Some(3));
        let of = |i: usize| parcel(&dir, &format!("{i}.ARW"), &["to"]);
        copy_all(&[0, 1, 2, 3], true, &of, &|_, _| Ok(()), &notes);
        assert_eq!(names(&dir.join("to")), ["0.ARW", "1.ARW", "2.ARW"]);
        assert_eq!(notes.results.borrow().iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moving_within_a_drive_is_all_or_nothing() {
        let dir = folder("within");
        for name in ["0.ARW", "0.xmp"] {
            fs::write(dir.join("from").join(name), name).unwrap();
        }
        let mut both = parcel(&dir, "0.ARW", &["to"]);
        both.files.push(dir.join("from/0.xmp"));
        both.places[0].push(dir.join("to/0.xmp"));
        fs::create_dir_all(dir.join("to")).unwrap();
        fs::write(dir.join("to/0.xmp"), "other").unwrap();
        assert!(move_within(&both, &|_| false).is_err());
        assert_eq!(names(&dir.join("from")), ["0.ARW", "0.xmp"]);
        fs::remove_file(dir.join("to/0.xmp")).unwrap();
        // another raw goes on using the .xmp file
        move_within(&both, &|path| path.ends_with("0.xmp")).unwrap();
        assert_eq!((names(&dir.join("from")), names(&dir.join("to")).len()), (vec!["0.xmp".to_owned()], 2));
        fs::remove_dir_all(dir).unwrap();
    }
}
