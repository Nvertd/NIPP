//! What NIPP asks the computer itself: which drives there are, the time of
//! day, and how busy the processor and the memory are.

use std::path::{Path, PathBuf};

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

#[cfg(not(windows))]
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
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        now.map_or(0, |t| t.as_secs() as i64)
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

/// Moves files to the Recycle Bin.
pub fn recycle(files: &[PathBuf]) -> Result<(), String> {
    inner::recycle(files)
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
    }
}
