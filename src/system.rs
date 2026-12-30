//! What NIPP asks the computer itself: which drives there are, the time of
//! day, and how busy the processor and the memory are.

use std::path::{Path, PathBuf};

/// Where deleted files go, as people know it.
pub const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

/// A path or name as it is shown. Names keep `\` between folders everywhere,
/// but only Windows writes it like that.
pub fn shown(text: &str) -> String {
    if cfg!(windows) || cfg!(test) { text.to_owned() } else { text.replace('\\', "/") }
}

/// A drive as the computer tells about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub root: PathBuf,
    pub name: String,
    /// Tells one memory card from another that gets the same letter.
    pub serial: u32,
    pub is_removable: bool,
}

/// The letter of the drive a path is on, if it has one.
pub fn letter(path: &Path) -> Option<char> {
    let text = path.to_string_lossy();
    let mut chars = text.trim_start_matches(r"\\?\").chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then_some(letter.to_ascii_uppercase())
}

/// The drive or share a path is on, `D:\` or the like.
pub fn root(path: &Path) -> PathBuf {
    inner::root(path)
}

#[cfg(windows)]
mod inner {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;

    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total: u64,
        free: u64,
        rest: [u64; 5],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_size: u32,
            serial: *mut u32,
            longest: *mut u32,
            flags: *mut u32,
            system: *mut u16,
            system_size: u32,
        ) -> i32;
        fn GetDiskFreeSpaceExW(path: *const u16, free: *mut u64, total: *mut u64, all_free: *mut u64) -> i32;
        fn SetThreadErrorMode(mode: u32, old: *mut u32) -> i32;
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
        fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn GetLocalTime(time: *mut [u16; 8]);
        fn SetThreadExecutionState(state: u32) -> u32;
    }

    #[repr(C)]
    struct FileOperation {
        window: *const u8,
        what: u32,
        from: *const u16,
        to: *const u16,
        flags: u16,
        was_aborted: i32,
        names: *const u8,
        title: *const u16,
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(operation: *mut FileOperation) -> i32;
    }

    pub fn root(path: &Path) -> PathBuf {
        use std::path::Component;
        match path.components().next() {
            Some(first @ Component::Prefix(_)) => {
                let text = first.as_os_str().to_string_lossy().to_uppercase();
                PathBuf::from(format!("{}\\", text.trim_start_matches(r"\\?\")))
            }
            _ => PathBuf::from(r"\"),
        }
    }

    pub fn keep_awake(on: bool) {
        const FROM_NOW_ON: u32 = 0x8000_0000;
        const SYSTEM: u32 = 1;
        // SAFETY: takes only flags
        unsafe { SetThreadExecutionState(if on { FROM_NOW_ON | SYSTEM } else { FROM_NOW_ON }) };
    }

    /// Whether files on this drive can go to the Recycle Bin.
    pub fn has_bin(path: &Path) -> bool {
        let name = wide(&root(path));
        // SAFETY: the text ends with a 0 and lives through the call
        unsafe { GetDriveTypeW(name.as_ptr()) == FIXED }
    }

    pub fn recycle(files: &[PathBuf]) -> Result<(), String> {
        const DELETE: u32 = 3;
        const SILENT: u16 = 0x4;
        const NO_QUESTIONS: u16 = 0x10;
        const TO_THE_BIN: u16 = 0x40;
        const NO_ERROR_WINDOW: u16 = 0x400;
        /// Asks before a file that does not fit in the bin is lost.
        const WARN: u16 = 0x4000;
        if files.is_empty() {
            return Ok(());
        }
        let mut from: Vec<u16> = files.iter().flat_map(|f| wide(f)).collect();
        from.push(0);
        let mut operation = FileOperation {
            window: std::ptr::null(),
            what: DELETE,
            from: from.as_ptr(),
            to: std::ptr::null(),
            flags: SILENT | NO_QUESTIONS | TO_THE_BIN | NO_ERROR_WINDOW | WARN,
            was_aborted: 0,
            names: std::ptr::null(),
            title: std::ptr::null(),
        };
        // SAFETY: the list of names ends with two zeros and lives through the call
        match unsafe { SHFileOperationW(&mut operation) } {
            0 if operation.was_aborted == 0 => Ok(()),
            0 => Err("it was not moved to the Recycle Bin".to_owned()),
            code => Err(format!("Windows could not move it to the Recycle Bin (error {code:#x})")),
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// The label and number of a drive, or nothing if it is empty.
    fn about(root: &Path) -> Option<(String, u32)> {
        let root = wide(root);
        let (mut name, mut serial) = ([0u16; 261], 0);
        let none = std::ptr::null_mut::<u32>;
        // SAFETY: the buffers live through the call, and their sizes are right
        let done = unsafe {
            SetThreadErrorMode(1, none()); // no window that asks for a card
            GetVolumeInformationW(
                root.as_ptr(),
                name.as_mut_ptr(),
                261,
                &mut serial,
                none(),
                none(),
                std::ptr::null_mut(),
                0,
            )
        };
        let end = name.iter().position(|c| *c == 0).unwrap_or(0);
        (done != 0).then(|| (String::from_utf16_lossy(&name[..end]), serial))
    }

    pub fn volumes() -> Vec<Volume> {
        // SAFETY: takes nothing
        let drives = unsafe { GetLogicalDrives() };
        let mut found = Vec::new();
        for n in (0..26u8).filter(|n| drives >> n & 1 == 1) {
            let root = PathBuf::from(format!(r"{}:\", (b'A' + n) as char));
            let name = wide(&root);
            // SAFETY: the text ends with a 0 and lives through the call
            let kind = unsafe { GetDriveTypeW(name.as_ptr()) };
            if kind != REMOVABLE && kind != FIXED {
                continue;
            }
            // a reader without a card can still tell about the last one
            if kind == REMOVABLE && !root.is_dir() {
                continue;
            }
            if let Some((name, serial)) = about(&root) {
                found.push(Volume { root, name, serial, is_removable: kind == REMOVABLE });
            }
        }
        found
    }

    pub fn free_space(root: &Path) -> Option<u64> {
        let (mut free, mut total, mut all) = (0, 0, 0);
        // SAFETY: as above
        let done = unsafe { GetDiskFreeSpaceExW(wide(root).as_ptr(), &mut free, &mut total, &mut all) };
        (done != 0).then_some(free)
    }

    pub fn memory() -> Option<(u64, u64)> {
        let mut status = MemoryStatus { length: size_of::<MemoryStatus>() as u32, ..Default::default() };
        // SAFETY: the structure has the layout and size Windows expects
        let done = unsafe { GlobalMemoryStatusEx(&mut status) };
        (done != 0).then_some((status.free, status.total))
    }

    pub fn processor_times() -> Option<(u64, u64)> {
        let (mut idle, mut kernel, mut user) = (0, 0, 0);
        // SAFETY: each is a time of 64 bits
        let done = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        (done != 0).then_some((idle, kernel + user)) // idle time is part of kernel
    }

    pub fn now() -> i64 {
        let mut t = [0u16; 8];
        // SAFETY: a date is 8 numbers of 16 bits
        unsafe { GetLocalTime(&mut t) };
        let days = crate::exif::days_from_date(t[0] as i64, t[1] as i64, t[3] as i64);
        days * 86400 + t[4] as i64 * 3600 + t[5] as i64 * 60 + t[6] as i64
    }
}

/// The seconds since 1970, moved to the time zone of the computer.
#[cfg(unix)]
fn wall_clock() -> i64 {
    /// `struct tm`, the same on Linux and macOS.
    #[repr(C)]
    struct Parts {
        numbers: [i32; 9],
        from_utc: i64,
        zone: *const u8,
    }
    unsafe extern "C" {
        fn localtime_r(time: *const i64, parts: *mut Parts) -> *mut Parts;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |t| t.as_secs() as i64);
    let mut parts = Parts { numbers: [0; 9], from_utc: 0, zone: std::ptr::null() };
    // SAFETY: both live through the call, and the layout is the system's
    let done = unsafe { localtime_r(&now, &mut parts) };
    if done.is_null() { now } else { now + parts.from_utc }
}

#[cfg(target_os = "macos")]
mod inner {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::{CString, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    #[repr(C)]
    #[derive(Default)]
    struct Space {
        block: u64,
        unit: u64,
        all: u32,
        free: u32,
        available: u32,
        rest: [u32; 3],
        more: [u64; 8],
    }

    unsafe extern "C" {
        fn statvfs(path: *const c_char, space: *mut Space) -> i32;
        fn sysctlbyname(name: *const c_char, old: *mut c_void, size: *mut usize, new: *mut c_void, len: usize) -> i32;
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, what: i32, out: *mut u32, count: *mut u32) -> i32;
        fn host_statistics64(host: u32, what: i32, out: *mut u32, count: *mut u32) -> i32;
        fn getpagesize() -> i32;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn object_getClass(object: *mut c_void) -> *mut c_void;
        fn class_addMethod(class: *mut c_void, name: *mut c_void, body: *const c_void, types: *const c_char) -> i8;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    fn text(path: &Path) -> Option<CString> {
        CString::new(path.as_os_str().as_bytes()).ok()
    }

    /// `/Volumes/SONY A`, or `/` for the drive of the Mac itself.
    pub fn root(path: &Path) -> PathBuf {
        if path.starts_with("/Volumes") && path.components().count() > 2 {
            let root: PathBuf = path.components().take(3).collect();
            // the Mac's own drive is there too, as a link
            if !root.is_symlink() {
                return root;
            }
        }
        PathBuf::from("/")
    }

    /// Has the system's own `caffeinate` keep the Mac awake. It ends with
    /// NIPP, whatever happens.
    pub fn keep_awake(on: bool) {
        static HELPER: Mutex<Option<Child>> = Mutex::new(None);
        let mut helper = HELPER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = helper.take() {
            _ = old.kill();
            _ = old.wait();
        }
        if on {
            let own = std::process::id().to_string();
            match Command::new("/usr/bin/caffeinate").args(["-i", "-w", &own]).spawn() {
                Ok(child) => *helper = Some(child),
                Err(e) => crate::log::write(&format!("ERROR keeping the Mac awake: {e}")),
            }
        }
    }

    pub fn has_bin(path: &Path) -> bool {
        root(path) == Path::new("/")
    }

    pub fn recycle(files: &[PathBuf]) -> Result<(), String> {
        files.iter().try_for_each(|file| to_trash(file))
    }

    /// As the Finder does it, so that "Put Back" knows the old place.
    fn to_trash(file: &Path) -> Result<(), String> {
        type Object = *mut c_void;
        let path = text(file).ok_or("its name can't be read")?;
        // SAFETY: each message is sent with the types that its method has, and
        // all objects live until the pool is emptied at the end
        unsafe {
            let class = |name: &std::ffi::CStr| objc_getClass(name.as_ptr());
            let name = |name: &std::ffi::CStr| sel_registerName(name.as_ptr());
            let send = objc_msgSend as unsafe extern "C" fn();
            let plain: unsafe extern "C" fn(Object, Object) -> Object = std::mem::transmute(send);
            let with_text: unsafe extern "C" fn(Object, Object, *const c_char) -> Object = std::mem::transmute(send);
            let with_object: unsafe extern "C" fn(Object, Object, Object) -> Object = std::mem::transmute(send);
            let trash: unsafe extern "C" fn(Object, Object, Object, *mut Object, *mut Object) -> i8 =
                std::mem::transmute(send);

            let pool = objc_autoreleasePoolPush();
            let path = with_text(class(c"NSString"), name(c"stringWithUTF8String:"), path.as_ptr());
            let result = if path.is_null() {
                Err("its name can't be read".to_owned())
            } else {
                let url = with_object(class(c"NSURL"), name(c"fileURLWithPath:"), path);
                let manager = plain(class(c"NSFileManager"), name(c"defaultManager"));
                let mut error: Object = std::ptr::null_mut();
                let what = name(c"trashItemAtURL:resultingItemURL:error:");
                if trash(manager, what, url, std::ptr::null_mut(), &mut error) != 0 {
                    Ok(())
                } else {
                    let why = plain(error, name(c"localizedDescription"));
                    let why = plain(why, name(c"UTF8String")) as *const c_char;
                    let why = (!why.is_null()).then(|| std::ffi::CStr::from_ptr(why).to_string_lossy().into_owned());
                    Err(why.unwrap_or("macOS could not move it to the Trash".to_owned()))
                }
            };
            objc_autoreleasePoolPop(pool);
            result
        }
    }

    static QUIT: AtomicBool = AtomicBool::new(false);
    static WINDOW: OnceLock<egui::Context> = OnceLock::new();

    /// Answers "Quit" in the menu and the Dock: not now. NIPP closes its
    /// window instead, which asks when there is still something to do.
    unsafe extern "C" fn not_yet(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> usize {
        QUIT.store(true, Ordering::Relaxed);
        if let Some(ctx) = WINDOW.get() {
            ctx.request_repaint();
        }
        0
    }

    /// Has "Quit" ask NIPP first. The app has to be running.
    pub fn catch_quit(ctx: &egui::Context) {
        type Object = *mut c_void;
        _ = WINDOW.set(ctx.clone());
        // SAFETY: as in `to_trash`, and the new method has the types it says
        let done = unsafe {
            let plain: unsafe extern "C" fn(Object, Object) -> Object =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let app = plain(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
            let helper = plain(app, sel_registerName(c"delegate".as_ptr()));
            !helper.is_null() && {
                let name = sel_registerName(c"applicationShouldTerminate:".as_ptr());
                class_addMethod(object_getClass(helper), name, not_yet as *const c_void, c"Q@:@".as_ptr()) != 0
            }
        };
        if !done {
            crate::log::write("ERROR Quit in the menu can't ask first");
        }
    }

    pub fn quit_asked() -> bool {
        QUIT.swap(false, Ordering::Relaxed)
    }

    /// What `diskutil` says about a drive: its number, and whether its card
    /// or stick can be taken out.
    fn about(root: &Path) -> Option<(u32, bool)> {
        let out = Command::new("/usr/sbin/diskutil").args(["info", "-plist"]).arg(root).stdin(Stdio::null()).output();
        let out = String::from_utf8(out.ok()?.stdout).ok()?;
        let after = |key: &str| Some(out.split_once(&format!("<key>{key}</key>"))?.1.trim_start());
        let is_on = |key: &str| after(key).is_some_and(|v| v.starts_with("<true/>"));
        after("VolumeName")?;
        let id = after("VolumeUUID").and_then(|v| v.strip_prefix("<string>")?.split_once('<')).map_or("", |(id, _)| id);
        // the usual short sum of a text (FNV)
        let serial = id.bytes().fold(0x811c_9dc5u32, |sum, b| (sum ^ b as u32).wrapping_mul(0x0100_0193));
        let is_removable = is_on("RemovableMedia") || is_on("RemovableMediaOrExternalDevice") && !is_on("Internal") && is_small(root);
        Some((if id.is_empty() { 0 } else { serial }, is_removable))
    }

    /// Some sticks and readers don't say that they can be taken out. Large
    /// external drives are no cards, and take long to look through.
    fn is_small(root: &Path) -> bool {
        const LARGE: u64 = 600_000_000_000;
        space(root).is_some_and(|s| s.all as u64 * s.unit < LARGE)
    }

    pub fn volumes() -> Vec<Volume> {
        /// Asked once for each drive that is plugged in.
        static KNOWN: Mutex<Option<HashMap<(PathBuf, u64, i64), Option<(u32, bool)>>>> = Mutex::new(None);
        let entries = std::fs::read_dir("/Volumes").into_iter().flatten().flatten().map(|e| e.path());
        let mut roots: Vec<PathBuf> = entries.filter(|p| !p.is_symlink() && p.is_dir()).collect();
        roots.sort();
        let own = std::fs::metadata("/").map_or(0, |m| m.dev());
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let known = known.get_or_insert_default();
        let mut found = Vec::new();
        let mut now = Vec::new();
        for root in roots {
            let Ok(meta) = std::fs::metadata(&root) else { continue };
            // an empty folder that a drive left behind
            if meta.dev() == own {
                continue;
            }
            let key = (root.clone(), meta.dev(), meta.ctime());
            let name = crate::places::folder_name(&root);
            if let Some((serial, is_removable)) = *known.entry(key.clone()).or_insert_with(|| about(&root)) {
                found.push(Volume { root, name, serial, is_removable });
            }
            now.push(key);
        }
        known.retain(|key, _| now.contains(key));
        found
    }

    fn space(path: &Path) -> Option<Space> {
        let path = text(path)?;
        let mut space = Space::default();
        // SAFETY: the text ends with a 0, and there is more room than needed
        let done = unsafe { statvfs(path.as_ptr(), &mut space) };
        (done == 0).then_some(space)
    }

    pub fn free_space(root: &Path) -> Option<u64> {
        space(root).map(|s| s.available as u64 * s.unit)
    }

    pub fn memory() -> Option<(u64, u64)> {
        const MEMORY: i32 = 4;
        let (mut all, mut size) = (0u64, 8);
        // free, active, inactive, wired, then 9 numbers of 64 bits, then what can be purged
        let (mut now, mut count) = ([0u32; 64], 38);
        // SAFETY: the sizes are right, and there is more room than needed
        let (done, page) = unsafe {
            let all = (&raw mut all).cast();
            let first = sysctlbyname(c"hw.memsize".as_ptr(), all, &mut size, std::ptr::null_mut(), 0);
            (first | host_statistics64(mach_host_self(), MEMORY, now.as_mut_ptr(), &mut count), getpagesize() as u64)
        };
        let free = (now[0] as u64 + now[2] as u64 + now[22] as u64) * page;
        (done == 0).then_some((free.min(all), all))
    }

    pub fn processor_times() -> Option<(u64, u64)> {
        const PROCESSOR: i32 = 3;
        let (mut ticks, mut count) = ([0u32; 4], 4); // user, system, idle, nice
        // SAFETY: the count says how much room there is
        let done = unsafe { host_statistics(mach_host_self(), PROCESSOR, ticks.as_mut_ptr(), &mut count) };
        (done == 0).then_some((ticks[2] as u64, ticks.iter().map(|t| *t as u64).sum()))
    }

    pub fn now() -> i64 {
        super::wall_clock()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod inner {
    use super::*;
    use std::fs;

    fn folders(of: &str) -> Vec<PathBuf> {
        let entries = fs::read_dir(of).into_iter().flatten().flatten();
        let mut found: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_dir()).collect();
        found.sort();
        found
    }

    pub fn root(path: &Path) -> PathBuf {
        let depth = |base: &str| path.starts_with(base).then(|| Path::new(base).components().count());
        let inside = depth("/media").map(|n| n + 1).or(depth("/run/media").map(|n| n + 2));
        match inside.or(depth("/Volumes").map(|n| n + 1)) {
            Some(n) => path.components().take(n).collect(),
            None => PathBuf::from("/"),
        }
    }

    pub fn keep_awake(_: bool) {}

    pub fn has_bin(path: &Path) -> bool {
        root(path) == Path::new("/") && std::env::home_dir().is_some()
    }

    /// Puts files where file managers on Linux look for deleted ones.
    pub fn recycle(files: &[PathBuf]) -> Result<(), String> {
        let bin = std::env::home_dir().unwrap_or_default().join(".local/share/Trash/files");
        fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let free = |n: usize| bin.join(if n == 0 { name.clone() } else { format!("{n} {name}") });
            let to = (0..).map(free).find(|p| !p.exists()).unwrap_or_default();
            fs::rename(file, to).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }

    /// Where Linux and macOS put drives that were plugged in.
    pub fn volumes() -> Vec<Volume> {
        let mut roots = folders("/media");
        roots.extend(folders("/run/media").iter().flat_map(|user| folders(&user.to_string_lossy())));
        roots.extend(folders("/Volumes"));
        let volume = |root: PathBuf| {
            let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Volume { root, name, serial: 0, is_removable: true }
        };
        roots.into_iter().map(volume).collect()
    }

    pub fn free_space(_: &Path) -> Option<u64> {
        None
    }

    pub fn memory() -> Option<(u64, u64)> {
        let text = fs::read_to_string("/proc/meminfo").ok()?;
        let value = |name: &str| {
            let line = text.lines().find(|l| l.starts_with(name))?;
            Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
        };
        Some((value("MemAvailable:")?, value("MemTotal:")?))
    }

    pub fn processor_times() -> Option<(u64, u64)> {
        let text = fs::read_to_string("/proc/stat").ok()?;
        let times: Vec<u64> = text.lines().next()?.split_whitespace().skip(1).filter_map(|n| n.parse().ok()).collect();
        Some((times.get(3)? + times.get(4)?, times.iter().take(8).sum()))
    }

    pub fn now() -> i64 {
        super::wall_clock()
    }
}

/// Drives inside the computer and those plugged in, without empty readers.
pub fn volumes() -> Vec<Volume> {
    inner::volumes()
}

/// Bytes that are free on a drive.
pub fn free_space(root: &Path) -> Option<u64> {
    inner::free_space(root)
}

/// Keeps the computer from going to sleep by itself. The thread that asked
/// for it has to end it.
pub fn keep_awake(on: bool) {
    inner::keep_awake(on);
}

pub fn has_bin(path: &Path) -> bool {
    inner::has_bin(path)
}

/// Moves files to the Recycle Bin, or the Trash.
pub fn recycle(files: &[PathBuf]) -> Result<(), String> {
    inner::recycle(files)
}

/// Has "Quit" of the Mac ask NIPP first. Elsewhere closing the window does.
pub fn catch_quit(_ctx: &egui::Context) {
    #[cfg(target_os = "macos")]
    inner::catch_quit(_ctx);
}

/// Whether "Quit" was chosen since the last time.
pub fn quit_asked() -> bool {
    #[cfg(target_os = "macos")]
    return inner::quit_asked();
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn free_memory_mb() -> Option<f32> {
    memory().map(|(free, _)| (free >> 20) as f32)
}

/// Free memory and all of it, in bytes.
pub fn memory() -> Option<(u64, u64)> {
    inner::memory()
}

/// How long the processor was idle, and idle or busy, so far.
pub fn processor_times() -> Option<(u64, u64)> {
    inner::processor_times()
}

/// Seconds since 1970 by the clock on the wall.
pub fn now() -> i64 {
    inner::now()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_come_from_windows_paths_only() {
        assert_eq!(letter(Path::new(r"e:\DCIM")), Some('E'));
        assert_eq!(letter(Path::new(r"\\?\F:\DCIM")), Some('F'));
        assert_eq!([letter(Path::new("/media/card")), letter(Path::new(r"\\server\share"))], [None, None]);
    }

    #[test]
    fn the_computer_answers() {
        let (free, all) = memory().unwrap();
        assert!(free <= all && all > 1 << 28);
        let (idle, total) = processor_times().unwrap();
        assert!(idle <= total && total > 0);
        assert!(now() > 1_700_000_000);
        volumes();
        let here = std::env::temp_dir();
        assert!(cfg!(target_os = "linux") || free_space(&here).unwrap() > 1 << 20);
        keep_awake(true);
        keep_awake(false);
    }

    /// Needs a card at `NIPP_CARD`, which the Mac build makes.
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore]
    fn a_card_and_the_trash() {
        let root = PathBuf::from(std::env::var("NIPP_CARD").unwrap());
        let card = volumes().into_iter().find(|v| v.root == root).unwrap();
        println!("{card:?}, free: {:?}", free_space(&root));
        assert!(card.is_removable && card.serial != 0 && !has_bin(&root));
        assert_eq!(super::root(&root.join("DCIM/a.jpg")), root);
        assert!(volumes().iter().all(|v| v.root != Path::new("/")));
        let home = std::env::home_dir().unwrap();
        assert!(has_bin(&home));
        let file = home.join(format!("nipp trash tëst {}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        recycle(std::slice::from_ref(&file)).unwrap();
        assert!(!file.exists());
        println!("missing file: {}", recycle(&[file]).unwrap_err());
    }
}
