//! What NIPP remembers for Export and UV/IR Convert, in a file of its own:
//! older versions share `more.json` and would lose what they don't know.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::develop::Colors;
use crate::formats::{Format, Look};
use crate::going::Plan;
use crate::log;
use crate::more::{NamePreset, PagePreset};
use crate::names::{Chip, Piece, Token};

/// Smallest and largest photos in the strip of UV/IR Convert.
pub const STRIP: (f32, f32) = (60.0, 320.0);

/// What the viewer of UV/IR Convert shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View {
    #[serde(rename = "orig")]
    Original,
    #[serde(rename = "wb")]
    Balanced,
    #[serde(rename = "swap")]
    Swapped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exports {
    /// The settings as they were left, on each of the two pages.
    pub export: Plan,
    pub converting: Plan,
    pub export_preset: String,
    pub convert_preset: String,
    /// Kept ones, for both.
    pub presets: Vec<PagePreset>,
    pub colors: Colors,
    /// Whether the factors by hand were ever set.
    pub is_set: bool,
    /// One or two.
    pub views: Vec<View>,
    /// Whether two views share one picture, with a line between them.
    pub is_split: bool,
    /// Photos converted at once. 0 stands for what suits this PC.
    pub at_once: usize,
    pub strip: f32,
    /// Kept names with the channel swap or the export format, and their place among the others.
    /// Older versions can't read those.
    pub names: Vec<(usize, NamePreset)>,
    /// The same for the settings of Copy and Move, and for their presets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_name: Option<Vec<Piece>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub move_name: Option<Vec<Piece>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copy_presets: Vec<(usize, PagePreset)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub move_presets: Vec<(usize, PagePreset)>,
}

pub fn has_swap(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| matches!(p, Piece::Token(chip) if matches!(chip.token, Token::Swap | Token::ExportFormat)))
}

impl Default for Exports {
    fn default() -> Self {
        let name = || Piece::Token(Chip::new(Token::Name));
        let plan = |look: Look, name: Vec<Piece>| Plan { look: Some(look), beside: true, name, ..Plan::default() };
        let within = |folder: &str| vec![Piece::Text(format!("{folder}\\")), name()];
        let tiff = Look { format: Format::Tiff, ..Look::default() };
        let mut web = Look { resize: true, ..Look::default() };
        web.tuning.jpeg_quality = 85;
        let swapped = vec![Piece::Token(Chip::new(Token::Swap)), Piece::Text("-".into()), name()];
        let uv = "UV/IR, 16-bit TIFF";
        let presets = [
            ("Web, 2048 px", plan(web, within("Web"))),
            ("Print, 16-bit TIFF", plan(tiff, within("Print"))),
            (uv, plan(tiff, swapped.clone())),
        ];
        Exports {
            export: plan(Look::default(), within("Exported")),
            converting: plan(tiff, swapped),
            export_preset: String::new(),
            convert_preset: uv.to_owned(),
            presets: presets.map(|(name, plan)| PagePreset { name: name.to_owned(), plan }).into(),
            colors: Colors::default(),
            is_set: false,
            views: vec![View::Original, View::Swapped],
            is_split: false,
            at_once: 0,
            strip: 130.0,
            names: Vec::new(),
            copy_name: None,
            move_name: None,
            copy_presets: Vec::new(),
            move_presets: Vec::new(),
        }
    }
}

impl Exports {
    fn path() -> PathBuf {
        log::data_folder().join("export.json")
    }

    pub fn load() -> Exports {
        let Ok(text) = fs::read_to_string(Self::path()) else { return Exports::default() };
        let read = serde_json::from_str::<Exports>(&text);
        let mut all = read.unwrap_or_else(|e| {
            log::write(&format!("ERROR export.json can't be read, so those settings start fresh: {e}"));
            Exports::default()
        });
        all.repair();
        all
    }

    /// Keeps values in range, whatever the file says.
    fn repair(&mut self) {
        let usual = Exports::default();
        for (plan, usual) in [(&mut self.export, &usual.export), (&mut self.converting, &usual.converting)] {
            plan.look = plan.look.or(usual.look);
        }
        self.presets.retain(|p| p.plan.look.is_some());
        let plans = [&mut self.export, &mut self.converting].into_iter().chain(self.presets.iter_mut().map(|p| &mut p.plan));
        for look in plans.filter_map(|p| p.look.as_mut()) {
            look.repair();
        }
        self.views.dedup();
        self.views.truncate(2);
        if self.views.is_empty() {
            self.views = usual.views;
        }
        self.at_once = self.at_once.min(64);
        self.strip = if self.strip.is_finite() { self.strip.clamp(STRIP.0, STRIP.1) } else { usual.strip };
        for factor in &mut self.colors.factors {
            *factor = if factor.is_finite() { factor.clamp(0.25, 4.0) } else { 1.0 };
        }
    }

    pub fn save(&self) {
        let text = serde_json::to_string_pretty(self).expect("these are plain values");
        if let Err(e) = fs::write(Self::path(), text) {
            log::write(&format!("ERROR saving export.json: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_odd_ones_are_repaired() {
        let mut all = Exports::default();
        all.repair();
        assert_eq!(all, Exports::default());
        let text = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<Exports>(&text).unwrap(), all);
        let mut odd: Exports = serde_json::from_str(r#"{"views": [], "at_once": 999, "export": {"to": []}}"#).unwrap();
        odd.repair();
        assert_eq!((odd.views.len(), odd.at_once), (2, 64));
        assert!(odd.export.look.is_some());
    }

    #[test]
    fn copying_saves_nothing_new() {
        // older versions share those settings
        let text = serde_json::to_string(&Plan::default()).unwrap();
        assert!(!text.contains("look") && !text.contains("beside"));
    }
}
