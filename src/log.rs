//! The log file, for finding out what went wrong.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::exif::date_from_days;

/// A log this large is put aside as `nipp-older.log` at the next start.
const MAX_SIZE: u64 = 2 << 20;

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

/// The part of the NIPP folder that is not copied to other computers.
const THIS_PC: &str = "This PC only";

/// Where settings and logs go: `This PC only` if the program is in the NIPP
/// folder, otherwise beside the program, or the usual place for app data if
/// neither can be written.
pub fn data_folder() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        let this_pc = exe.ancestors().skip(1).map(|dir| dir.join(THIS_PC)).find(|dir| dir.is_dir());
        // nothing may be written into a Mac app
        let is_app = exe.ancestors().any(|dir| dir.extension().is_some_and(|e| e == "app"));
        let usual = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" };
        let beside = this_pc.as_deref().or(exe.parent()).map(|dir| dir.join("NIPP data")).filter(|_| !is_app);
        let app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(usual)))
            .map(|dir| dir.join("NIPP"));
        let usable = |dir: &PathBuf| {
            let probe = dir.join("can-write.tmp");
            fs::create_dir_all(dir).is_ok() && File::create(&probe).is_ok() && fs::remove_file(&probe).is_ok()
        };
        beside.into_iter().chain(app_data).find(usable).unwrap_or_else(|| std::env::temp_dir().join("NIPP"))
    })
}

pub fn path() -> PathBuf {
    data_folder().join("nipp.log")
}

pub fn start() {
    let path = path();
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SIZE) {
        let _ = fs::rename(&path, path.with_file_name("nipp-older.log"));
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = LOG.set(Mutex::new(file));
    }
    std::panic::set_hook(Box::new(|info| write(&format!("CRASH {info}"))));
}

pub fn write(line: &str) {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = time.as_secs() as i64;
    let ((y, m, d), s) = (date_from_days(secs / 86400), secs % 86400);
    let line = format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{:03} UTC  {line}\r\n",
        s / 3600,
        s / 60 % 60,
        s % 60,
        time.subsec_millis()
    );
    if let Some(log) = LOG.get() {
        let _ = log.lock().unwrap_or_else(|e| e.into_inner()).write_all(line.as_bytes());
    }
}
