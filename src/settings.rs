//! Everything NIPP remembers between runs, in `settings.json`.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::data_line::{self, Fact};
use crate::filter::Attr;
use crate::group;
use crate::keys::{Action, Keys};
use crate::log;
use crate::more::More;
use crate::names::Piece;
use crate::viewer::Target;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Sort {
    Time,
    Name,
    Stars,
}

impl Sort {
    pub const ALL: [(Sort, &'static str); 3] =
        [(Sort::Time, "Capture time"), (Sort::Name, "File name"), (Sort::Stars, "Stars, high to low")];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum GoTo {
    Photo,
    Group,
}

/// Moving on by itself after a photo was marked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advance {
    pub on: bool,
    pub after_keep: bool,
    pub after_reject: bool,
    pub after_stars: bool,
    pub after_color: bool,
    pub after_keyword: bool,
    pub to: GoTo,
    /// Whether to go on to the next group after the last photo of one.
    pub into_next_group: bool,
}

impl Default for Advance {
    fn default() -> Self {
        Advance {
            on: true,
            after_keep: true,
            after_reject: true,
            after_stars: false,
            after_color: false,
            after_keyword: false,
            to: GoTo::Photo,
            into_next_group: true,
        }
    }
}

/// What the summary on the home page shows.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Summary {
    Formats,
    Orientation,
    Span,
    Cameras,
    Lenses,
}

impl Summary {
    pub const ALL: [(Summary, &'static str); 5] = [
        (Summary::Formats, "Formats"),
        (Summary::Orientation, "Orientation"),
        (Summary::Span, "Time span"),
        (Summary::Cameras, "Cameras"),
        (Summary::Lenses, "Lenses"),
    ];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NameFormat {
    pub name: String,
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip)]
    pub more: More,
    pub folder: PathBuf,
    pub subfolders: bool,
    pub light: bool,
    /// Size of the window, in points.
    pub window: Option<[f32; 2]>,
    pub maximized: bool,

    /// What Alpha 18 goes by. Later versions have it in `more`.
    pub double_click_opens: bool,
    pub arrows_change_group: bool,
    pub summary: Vec<Summary>,

    pub grouping: bool,
    pub groups: group::Settings,
    pub collapse_stacks: bool,
    pub collapse_groups: bool,
    pub sort: Sort,
    pub advance: Advance,
    /// Screen pixels for each pixel of the photo.
    pub magnify: f32,
    pub magnify_to: Target,
    /// Keys that were changed.
    pub keys: Keys,
    /// Formats for new names that were saved.
    pub name_formats: Vec<NameFormat>,

    /// What the line about the photo shows.
    pub data_line: Vec<Fact>,

    pub show_filters: bool,
    pub show_groups: bool,
    pub filter_order: Vec<Attr>,
    pub filters_shown: Vec<Attr>,
    pub filters_folded: Vec<Attr>,

    /// Sizes in points.
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub grid_thumb: f32,
    pub strip_thumb: f32,
}

pub const LEFT: f32 = 215.0;
pub const RIGHT: f32 = 160.0;
pub const BOTTOM: f32 = 190.0;
const OLD_BOTTOM: f32 = 166.0;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            more: More::default(),
            folder: PathBuf::from(r"E:\DCIM"),
            subfolders: true,
            light: false,
            window: None,
            maximized: false,
            double_click_opens: false,
            arrows_change_group: false,
            summary: Summary::ALL.map(|(s, _)| s).to_vec(),
            grouping: true,
            groups: group::Settings::default(),
            collapse_stacks: true,
            collapse_groups: false,
            sort: Sort::Time,
            advance: Advance::default(),
            magnify: 1.0,
            magnify_to: Target::Pointer,
            keys: Keys::default(),
            name_formats: Vec::new(),
            data_line: data_line::USUAL.to_vec(),
            show_filters: true,
            show_groups: true,
            filter_order: Attr::PANEL.to_vec(),
            filters_shown: Attr::SHOWN_FIRST.to_vec(),
            filters_folded: Vec::new(),
            left: LEFT,
            right: RIGHT,
            bottom: BOTTOM,
            grid_thumb: 205.0,
            strip_thumb: 112.0,
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        log::data_folder().join("settings.json")
    }

    pub fn load() -> Settings {
        let text = fs::read_to_string(Self::path()).unwrap_or_else(|_| "{}".to_owned());
        let mut settings: Settings = serde_json::from_str(&text).unwrap_or_else(|e| {
            log::write(&format!("ERROR the settings can't be read, so they start fresh: {e}"));
            Settings::default()
        });
        settings.repair();
        settings.more = More::load().unwrap_or_else(|| {
            // the first start after an older version
            if settings.bottom == OLD_BOTTOM {
                settings.bottom = BOTTOM;
            }
            More::default()
        });
        settings.keys.add(&settings.more.keys);
        settings
    }

    /// Keeps values in range, whatever the file says.
    fn repair(&mut self) {
        self.filter_order.retain(|a| Attr::PANEL.contains(a));
        for attr in Attr::PANEL {
            if !self.filter_order.contains(&attr) {
                self.filter_order.push(attr);
            }
        }
        data_line::repair(&mut self.data_line);
        let fix = |v: &mut f32, (low, high): (f32, f32), usual: f32| {
            *v = if v.is_finite() { v.clamp(low, high) } else { usual };
        };
        if let Target::Spot(column, row) = &mut self.magnify_to {
            (*column, *row) = ((*column).min(2), (*row).min(2));
        }
        fix(&mut self.magnify, (0.05, 8.0), 1.0);
        fix(&mut self.grid_thumb, (110.0, 480.0), 205.0);
        fix(&mut self.strip_thumb, (60.0, 320.0), 112.0);
        fix(&mut self.left, (170.0, 420.0), LEFT);
        fix(&mut self.right, (112.0, 1100.0), RIGHT);
        fix(&mut self.bottom, (112.0, 420.0), BOTTOM);
    }

    pub fn save(&self) {
        let text = serde_json::to_string_pretty(self).expect("settings are plain values");
        if let Err(e) = fs::write(Self::path(), text) {
            log::write(&format!("ERROR saving the settings: {e}"));
        }
        More { keys: self.keys.only(&Action::NEW), ..self.more.clone() }.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_and_odd_settings_still_load() {
        let text = r#"{"light": true, "magnify": 90, "filter_order": ["Iso"], "advance": {"on": false}, "gone": 1,
            "magnify_to": {"Spot": [9, 1]}, "keys": {"Keep": ["V"], "Dance": ["Q"], "Reject": ["Ctrl+Nothing"]}}"#;
        let mut s: Settings = serde_json::from_str(text).unwrap();
        s.repair();
        assert!(s.light && !s.advance.on && s.advance.after_keep);
        assert_eq!((s.magnify, s.filter_order.len(), s.filter_order[0]), (8.0, 19, Attr::Iso));
        assert_eq!(s.magnify_to, Target::Spot(2, 1));
        assert_eq!((s.keys.label(Action::Keep), s.keys.label(Action::Reject)), ("V".into(), "X".into()));
        let same: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(same, s);
    }
}
