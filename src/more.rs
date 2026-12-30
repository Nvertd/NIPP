//! What NIPP remembers beyond `settings.json`, which older versions read as
//! well: they would lose what they don't know. Kept in `more.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};

use crate::exports::{Exports, has_swap};
use crate::filter::{Attr, Filters};
use crate::keys::Keys;
use crate::log;
use crate::going::Plan;
use crate::names::{self, Letters, Piece};
use crate::places::Kind;
use crate::tasks::Op;

/// Sets of folders whose filters are remembered.
const MOST: usize = 60;

/// Smallest and largest photos in the strip at the bottom.
pub const FILM: (f32, f32) = (48.0, 320.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct More {
    /// The folders that were open last.
    pub folders: Vec<PathBuf>,
    pub double_click: bool,
    pub marking_bar: bool,
    /// Whether the strip at the bottom sizes its photos by itself.
    pub film_fits: bool,
    pub film_thumb: f32,
    /// Whether a photo that is on two cards shows once.
    pub twins_once: bool,
    /// Filters that only show with several folders.
    pub extras_hidden: Vec<Attr>,
    pub extras_folded: Vec<Attr>,
    /// Changed keys of what older versions don't have.
    pub keys: Keys,
    /// Seconds to add to the times of photos from a folder, by its id.
    pub clocks: BTreeMap<String, i64>,
    /// The latest first.
    #[serde(deserialize_with = "those_that_fit")]
    pub visits: Vec<Visit>,
    /// Kept names for "Path and name". `None` until there are any.
    pub name_presets: Option<Vec<NamePreset>>,
    /// The settings of Copy and Move as they were left, and kept ones.
    pub copy: Plan,
    pub moving: Plan,
    pub copy_preset: String,
    pub move_preset: String,
    pub copy_presets: Vec<PagePreset>,
    pub move_presets: Vec<PagePreset>,
    /// The page of File Operations that was used last, besides Delete.
    pub last_page: Op,
    /// Whether File Operations deletes for good.
    pub for_good: bool,
    /// The list of tokens: closed parts, and whether it leaves out those
    /// that no photo has.
    pub tokens_folded: Vec<String>,
    pub tokens_hidden: bool,
    /// Width of the left side of File Operations.
    pub file_left: f32,
    /// Export and UV/IR Convert, which have a file of their own.
    #[serde(skip)]
    pub out: Exports,
}

/// A name with its folders, kept under a name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamePreset {
    pub name: String,
    pub pieces: Vec<Piece>,
    pub letters: Letters,
}

/// Settings of Copy or Move, kept under a name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PagePreset {
    pub name: String,
    pub plan: Plan,
}

pub const FILE_LEFT: f32 = 384.0;

impl Default for More {
    fn default() -> Self {
        More {
            folders: Vec::new(),
            double_click: true,
            marking_bar: true,
            film_fits: true,
            film_thumb: 160.0,
            twins_once: true,
            extras_hidden: Vec::new(),
            extras_folded: Vec::new(),
            keys: Keys::default(),
            clocks: BTreeMap::new(),
            visits: Vec::new(),
            name_presets: None,
            copy: Plan::default(),
            moving: Plan::default(),
            copy_preset: String::new(),
            move_preset: String::new(),
            copy_presets: Vec::new(),
            move_presets: Vec::new(),
            last_page: Op::Rename,
            for_good: false,
            tokens_folded: Vec::new(),
            tokens_hidden: false,
            file_left: FILE_LEFT,
            out: Exports::default(),
        }
    }
}

/// Folders that were open together, and how they were left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visit {
    pub spots: Vec<Spot>,
    pub photos: usize,
    /// Seconds since 1970, by the clock on the wall.
    pub when: i64,
    pub filters: Filters,
    /// The file of the photo in view.
    pub photo: Option<PathBuf>,
    pub photo_view: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// Leaves out what another version may have saved in its own way.
fn those_that_fit<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Visit>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect())
}

impl More {
    /// The kept names, with those of before if there were none yet.
    pub fn start_presets(&mut self, own: &[(String, Vec<Piece>)]) {
        if self.name_presets.is_some() {
            return;
        }
        let ready = names::presets().into_iter().map(|(name, pieces)| (name.to_owned(), pieces));
        let mut all: Vec<NamePreset> = Vec::new();
        for (name, pieces) in ready.chain(own.iter().cloned()) {
            let preset = NamePreset { name, pieces, letters: Letters::AsTheyAre };
            if !all.contains(&preset) {
                all.push(preset);
            }
        }
        self.name_presets = Some(all);
    }

    fn path() -> PathBuf {
        log::data_folder().join("more.json")
    }

    /// `None` if nothing was saved yet.
    pub fn load() -> Option<More> {
        let text = fs::read_to_string(Self::path()).ok()?;
        let more = serde_json::from_str::<More>(&text);
        let mut more = more.inspect_err(|e| log::write(&format!("ERROR more.json can't be read: {e}"))).ok()?;
        more.film_thumb = if more.film_thumb.is_finite() { more.film_thumb.clamp(FILM.0, FILM.1) } else { 160.0 };
        more.out = Exports::load();
        more.join();
        Some(more)
    }

    /// Puts back what is kept in the other file.
    fn join(&mut self) {
        let more = self;
        for (at, name) in std::mem::take(&mut more.out.names) {
            let names = more.name_presets.get_or_insert_default();
            names.insert(at.min(names.len()), name);
        }
        for (plan, name) in [(&mut more.copy, more.out.copy_name.take()), (&mut more.moving, more.out.move_name.take())] {
            plan.name = name.unwrap_or(std::mem::take(&mut plan.name));
        }
        let odd = (std::mem::take(&mut more.out.copy_presets), std::mem::take(&mut more.out.move_presets));
        for (all, odd) in [(&mut more.copy_presets, odd.0), (&mut more.move_presets, odd.1)] {
            for (at, preset) in odd {
                all.insert(at.min(all.len()), preset);
            }
        }
    }

    /// What older versions can read, and the rest.
    fn apart(&self) -> (More, Exports) {
        let (mut more, mut out) = (self.clone(), self.out.clone());
        if let Some(names) = &mut more.name_presets {
            let odd = names.iter().enumerate().filter(|(_, p)| has_swap(&p.pieces));
            out.names = odd.map(|(i, p)| (i, p.clone())).collect();
            names.retain(|p| !has_swap(&p.pieces));
        }
        // the same goes for the names that Copy and Move give
        for (plan, name) in [(&mut more.copy, &mut out.copy_name), (&mut more.moving, &mut out.move_name)] {
            *name = has_swap(&plan.name).then(|| std::mem::replace(&mut plan.name, Plan::default().name));
        }
        let presets = [(&mut more.copy_presets, &mut out.copy_presets), (&mut more.move_presets, &mut out.move_presets)];
        for (all, odd) in presets {
            *odd = all.iter().cloned().enumerate().filter(|(_, p)| has_swap(&p.plan.name)).collect();
            all.retain(|p| !has_swap(&p.plan.name));
        }
        (more, out)
    }

    pub fn save(&self) {
        let (more, out) = self.apart();
        out.save();
        let text = serde_json::to_string_pretty(&more).expect("these are plain values");
        if let Err(e) = fs::write(Self::path(), text) {
            log::write(&format!("ERROR saving more.json: {e}"));
        }
    }

    pub fn visit(&self, ids: &[String]) -> Option<&Visit> {
        self.visits.iter().find(|v| v.is_of(ids))
    }

    /// Puts a visit first, in place of the one before to the same folders.
    pub fn remember(&mut self, visit: Visit) {
        let ids: Vec<String> = visit.spots.iter().map(|s| s.id.clone()).collect();
        self.visits.retain(|v| !v.is_of(&ids));
        self.visits.insert(0, visit);
        self.visits.truncate(MOST);
    }
}

impl Visit {
    /// Whether it was to these folders, in any order.
    pub fn is_of(&self, ids: &[String]) -> bool {
        self.spots.len() == ids.len() && self.spots.iter().all(|s| ids.contains(&s.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(ids: &[&str], photos: usize) -> Visit {
        let spots = ids.iter().map(|id| Spot { id: (*id).into(), ..Spot::default() }).collect();
        Visit { spots, photos, ..Visit::default() }
    }

    #[test]
    fn the_same_folders_are_one_visit() {
        let mut more = More::default();
        more.remember(visit(&["a"], 1));
        more.remember(visit(&["a", "b"], 2));
        more.remember(visit(&["b", "a"], 3));
        more.remember(visit(&["a"], 4));
        assert_eq!(more.visits.iter().map(|v| v.photos).collect::<Vec<_>>(), [4, 3]);
        assert_eq!(more.visit(&["a".into(), "b".into()]).unwrap().photos, 3);
        assert!(more.visit(&["b".into()]).is_none());
    }

    /// Alpha 20 can't read a plan with the channel swap in it.
    #[test]
    fn older_versions_can_read_the_rest() {
        let swap = vec![Piece::Token(names::Chip::new(names::Token::Swap))];
        let mut more = More::default();
        more.copy.name = swap.clone();
        let plan = Plan { name: swap, ..Plan::default() };
        more.copy_presets = vec![PagePreset { name: "a".into(), plan: Plan::default() }, PagePreset { name: "b".into(), plan }];
        let (shared, out) = more.apart();
        assert!(!serde_json::to_string(&shared).unwrap().contains("Swap"));
        let mut back: More = serde_json::from_str(&serde_json::to_string(&shared).unwrap()).unwrap();
        back.out = serde_json::from_str(&serde_json::to_string(&out).unwrap()).unwrap();
        back.join();
        assert_eq!((back.copy, back.copy_presets), (more.copy, more.copy_presets));
    }

    #[test]
    fn filters_are_kept_and_odd_visits_are_left_out() {
        let mut more = More::default();
        let mut one = visit(&["a"], 1);
        one.filters.flip(Attr::Rating, "4 stars");
        one.filters.match_all = false;
        more.remember(one);
        let text = serde_json::to_string(&more).unwrap();
        assert_eq!(serde_json::from_str::<More>(&text).unwrap(), more);
        let odd = text.replacen("\"visits\":[", "\"visits\":[{\"filters\":{\"rules\":[{\"attr\":\"Smell\"}]}},", 1);
        assert_eq!(serde_json::from_str::<More>(&odd).unwrap(), more);
    }
}
