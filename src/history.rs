//! The jobs of before, one file for each in the folder `History`.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use crate::log;
use crate::tasks::Record;

const MOST: usize = 40;

pub struct History {
    /// The latest first, each with its file.
    pub records: Vec<(PathBuf, Record)>,
    older: Option<Receiver<Vec<(PathBuf, Record)>>>,
}

fn folder() -> PathBuf {
    log::data_folder().join("History")
}

impl History {
    /// Reads what there is in the background.
    pub fn load(ctx: &egui::Context) -> History {
        let (tell, older) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut files: Vec<PathBuf> = fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path()).collect();
            files.retain(|f| f.extension().is_some_and(|e| e == "json"));
            files.sort();
            files.reverse();
            for file in files.split_off(files.len().min(MOST)) {
                let _ = fs::remove_file(file);
            }
            let read = |file: PathBuf| {
                let text = fs::read_to_string(&file).ok()?;
                let record = serde_json::from_str(&text);
                Some((file, record.inspect_err(|e| log::write(&format!("ERROR in the history: {e}"))).ok()?))
            };
            let _ = tell.send(files.into_iter().filter_map(read).collect());
            ctx.request_repaint();
        });
        History { records: Vec::new(), older: Some(older) }
    }

    pub fn update(&mut self) {
        if let Some(older) = self.older.as_ref().and_then(|o| o.try_recv().ok()) {
            self.records.extend(older);
            self.older = None;
        }
    }

    pub fn add(&mut self, mut record: Record) {
        if record.began == 0 {
            record.began = crate::system::now(); // it never began
        }
        let name = |n: usize| folder().join(format!("{:012}-{n}.json", record.began));
        let file = (0..).map(name).find(|f| !f.exists()).unwrap_or_default();
        let saved = fs::create_dir_all(folder()).and_then(|()| {
            let text = serde_json::to_string(&record).expect("these are plain values");
            fs::write(&file, text)
        });
        if let Err(e) = saved {
            log::write(&format!("ERROR saving the history: {e}"));
        }
        self.records.insert(0, (file, record));
        for (file, _) in self.records.split_off(self.records.len().min(MOST)) {
            let _ = fs::remove_file(file);
        }
    }

    pub fn clear(&mut self) {
        for (file, _) in self.records.drain(..) {
            let _ = fs::remove_file(file);
        }
    }
}
