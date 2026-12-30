//! The keys, and what each one does. Every key can be changed in the
//! settings, except Escape, which always goes one step back.

use std::collections::BTreeMap;

use egui::{Event, Key, Modifiers};
use serde::{Deserialize, Serialize};

use crate::marks::Tag;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Previous,
    Next,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    Keep,
    Reject,
    Reset,
    Stars(u8),
    Color(Tag),
    Advance,
    PhotoOrGrid,
    Grid,
    Magnify,
    Grouping,
    Filters,
    Data,
    SelectAll,
    Home,
    Browse,
    Shortcuts,
    MarkingBar,
    SendTo,
}

/// All actions, in the parts the settings show them in.
pub const PARTS: [(&str, &[Action]); 4] = [
    (
        "Marking",
        &[
            Action::Keep,
            Action::Reject,
            Action::Reset,
            Action::Stars(0),
            Action::Stars(1),
            Action::Stars(2),
            Action::Stars(3),
            Action::Stars(4),
            Action::Stars(5),
            Action::Color(Tag::Red),
            Action::Color(Tag::Orange),
            Action::Color(Tag::Yellow),
            Action::Color(Tag::Green),
            Action::Color(Tag::Blue),
            Action::Color(Tag::Pink),
            Action::Color(Tag::Purple),
            Action::Advance,
        ],
    ),
    (
        "Moving around",
        &[
            Action::Previous,
            Action::Next,
            Action::Up,
            Action::Down,
            Action::PageUp,
            Action::PageDown,
            Action::First,
            Action::Last,
            Action::SelectAll,
        ],
    ),
    (
        "View",
        &[
            Action::PhotoOrGrid,
            Action::Grid,
            Action::Magnify,
            Action::Grouping,
            Action::Filters,
            Action::MarkingBar,
            Action::Data,
        ],
    ),
    ("Program", &[Action::SendTo, Action::Home, Action::Browse, Action::Shortcuts]),
];

impl Action {
    /// Actions that Alpha 18 doesn't know. It would forget their keys.
    pub const NEW: [Action; 2] = [Action::MarkingBar, Action::SendTo];

    pub fn all() -> impl Iterator<Item = Action> {
        PARTS.iter().flat_map(|(_, actions)| actions.iter().copied())
    }

    pub fn name(self) -> String {
        match self {
            Action::Previous => "Previous photo",
            Action::Next => "Next photo",
            Action::Up => "Previous group, or one row up in the grid",
            Action::Down => "Next group, or one row down in the grid",
            Action::PageUp => "One page up in the grid",
            Action::PageDown => "One page down in the grid",
            Action::First => "First photo",
            Action::Last => "Last photo",
            Action::Keep => "Keep",
            Action::Reject => "Reject",
            Action::Reset => "Clear keep or reject",
            Action::Stars(0) => "No stars",
            Action::Stars(1) => "1 star",
            Action::Stars(n) => return format!("{n} stars"),
            Action::Color(tag) => return format!("{} tag", tag.name()),
            Action::Advance => "Next after marking, on or off",
            Action::PhotoOrGrid => "Photo or grid",
            Action::Grid => "Grid",
            Action::Magnify => "Magnify, on or off",
            Action::Grouping => "Grouping, on or off",
            Action::Filters => "Show or hide filters",
            Action::Data => "All data of the photo",
            Action::SelectAll => "Select all",
            Action::Home => "Home page",
            Action::Browse => "Browse for a folder",
            Action::Shortcuts => "List of shortcuts",
            Action::MarkingBar => "Show or hide the marking bar",
            Action::SendTo => "Send to",
        }
        .to_owned()
    }

    /// Other words people may look for.
    fn also(self) -> &'static str {
        match self {
            Action::Keep => "pick mark",
            Action::Reject => "mark",
            Action::Reset => "unmark undecided",
            Action::Stars(_) => "rating",
            Action::Color(_) => "color label",
            Action::Previous | Action::Next => "move",
            Action::Up | Action::Down => "move stack",
            Action::Magnify => "zoom",
            Action::Data => "metadata info",
            Action::Grouping => "groups stacks",
            Action::Browse => "open",
            Action::SendTo => "rename delete tool",
            Action::MarkingBar => "stars colors keywords",
            _ => "",
        }
    }

    /// Whether this is what `text` looks for: words of its name, or one of
    /// its keys.
    pub fn fits(self, text: &str, keys: &Keys) -> bool {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return true;
        }
        let part = PARTS.iter().find(|(_, actions)| actions.contains(&self)).map_or("", |(part, _)| part);
        let name = format!("{} {} {part}", self.name(), self.also()).to_lowercase();
        // a letter alone is a key, not every name with that letter
        if text.chars().count() == 1 {
            return keys.of(self).iter().any(|combo| combo.fits(&text));
        }
        let has = |word: &str| match word.chars().count() {
            0 | 1 => name.split(' ').any(|w| w == word),
            _ => name.contains(word),
        };
        text.split_whitespace().all(has) || keys.of(self).iter().any(|combo| combo.fits(&text))
    }

    /// Whether it goes on while the key is held.
    pub fn repeats(self) -> bool {
        use Action::*;
        matches!(self, Previous | Next | Up | Down | PageUp | PageDown)
    }

    fn usual_keys(self) -> Vec<Combo> {
        let keys: &[Key] = match self {
            Action::Previous => &[Key::ArrowLeft],
            Action::Next => &[Key::ArrowRight],
            Action::Up => &[Key::ArrowUp],
            Action::Down => &[Key::ArrowDown],
            Action::PageUp => &[Key::PageUp],
            Action::PageDown => &[Key::PageDown],
            Action::First => &[Key::Home],
            Action::Last => &[Key::End],
            Action::Keep => &[Key::K, Key::P],
            Action::Reject => &[Key::X],
            Action::Reset => &[Key::U],
            Action::Stars(0) => &[Key::Num0],
            Action::Stars(1) => &[Key::Num1],
            Action::Stars(2) => &[Key::Num2],
            Action::Stars(3) => &[Key::Num3],
            Action::Stars(4) => &[Key::Num4],
            Action::Stars(_) => &[Key::Num5],
            Action::Color(Tag::Red) => &[Key::Num6],
            Action::Color(Tag::Yellow) => &[Key::Num7],
            Action::Color(Tag::Green) => &[Key::Num8],
            Action::Color(Tag::Blue) => &[Key::Num9],
            Action::Color(Tag::Orange | Tag::Pink | Tag::Purple) => &[],
            Action::Advance => &[Key::A],
            Action::PhotoOrGrid => &[Key::Enter, Key::Space],
            Action::Grid => &[Key::G],
            Action::Magnify => &[Key::Z],
            Action::Grouping => &[Key::B],
            Action::Filters => &[Key::L],
            Action::Data => &[Key::I],
            Action::Home => &[Key::H],
            Action::Shortcuts => &[Key::Questionmark],
            Action::MarkingBar => &[Key::M],
            Action::SendTo => &[Key::S],
            Action::SelectAll => return vec![Combo { ctrl: true, ..Combo::of(Key::A) }],
            Action::Browse => return vec![Combo { ctrl: true, ..Combo::of(Key::O) }],
        };
        keys.iter().map(|key| Combo::of(*key)).collect()
    }

    /// What the settings file calls it.
    fn id(self) -> String {
        format!("{self:?}")
    }
}

/// A key, alone or together with others that are held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combo {
    pub key: Key,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Combo {
    const fn of(key: Key) -> Combo {
        Combo { key, ctrl: false, alt: false, shift: false }
    }

    /// Ctrl, Alt or Shift, pressed and released by itself.
    pub fn tapped(key: Key) -> Combo {
        Combo::of(key)
    }

    pub fn pressed(key: Key, held: Modifiers) -> Combo {
        // Shift is already part of what makes a "?"
        let is_sign = key.symbol_or_name().chars().all(|c| !c.is_alphanumeric()) && !is_arrow(key);
        Combo { key, ctrl: held.command || held.ctrl, alt: held.alt, shift: held.shift && !is_sign }
    }

    pub fn label(self) -> String {
        let key = match self.key {
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            Key::PageUp => "PgUp",
            Key::PageDown => "PgDn",
            Key::Minus => "-",
            Key::ControlLeft => "Left Ctrl",
            Key::ControlRight => "Right Ctrl",
            Key::AltLeft => "Left Alt",
            Key::AltRight => "Right Alt",
            Key::ShiftLeft => "Left Shift",
            Key::ShiftRight => "Right Shift",
            Key::Quote => "'",
            key => key.symbol_or_name(),
        };
        let label = self.with_held(key);
        // settings files say Ctrl and Alt everywhere
        if cfg!(target_os = "macos") && !cfg!(test) {
            return label.replace("Ctrl+", "Cmd+").replace("Alt+", "Option+").replace(" Alt", " Option");
        }
        label
    }

    /// Whether `text`, in lower case, is this key or a part of it: "ctrl+a",
    /// "ctrl a", "ctrl" and "a" all find Ctrl+A.
    fn fits(self, text: &str) -> bool {
        let label = self.label().to_lowercase();
        let parts: Vec<&str> = label.split(['+', ' ']).filter(|part| !part.is_empty()).collect();
        let is_part = |word: &str| match word.chars().count() {
            1 => parts.contains(&word),
            _ => parts.iter().any(|part| part.starts_with(word)),
        };
        let mut words = text.split(['+', ' ']).filter(|word| !word.is_empty()).peekable();
        label == text || (words.peek().is_some() && words.all(is_part))
    }

    fn with_held(self, key: &str) -> String {
        let held = [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")];
        held.iter().filter(|(on, _)| *on).map(|(_, name)| *name).chain([key]).collect()
    }

    fn from_text(text: &str) -> Option<Combo> {
        let mut parts = text.split('+').rev();
        let mut combo = Combo::of(Key::from_name(parts.next()?)?);
        for part in parts {
            match part {
                "Ctrl" => combo.ctrl = true,
                "Alt" => combo.alt = true,
                "Shift" => combo.shift = true,
                _ => return None,
            }
        }
        Some(combo)
    }
}

pub fn is_arrow(key: Key) -> bool {
    matches!(key, Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight)
}

/// Whether a key changes what others do while it is held.
pub fn is_held_with_others(key: Key) -> bool {
    use Key::*;
    matches!(key, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight)
}

/// Notices when Ctrl, Alt or Shift is pressed and released without anything in
/// between, so that they can be keys of their own and still go with others.
#[derive(Default)]
pub struct Taps {
    down: Option<Key>,
}

impl Taps {
    /// Takes in the next event. Returns the key when one was tapped.
    pub fn next(&mut self, event: &Event) -> Option<Key> {
        match event {
            Event::Key { repeat: true, .. } => {}
            Event::Key { key: Key::SuperLeft | Key::SuperRight, .. } => self.down = None,
            Event::Key { key, pressed: true, .. } => self.down = is_held_with_others(*key).then_some(*key),
            Event::Key { key, pressed: false, .. } if self.down == Some(*key) => return self.down.take(),
            Event::PointerButton { .. } | Event::MouseWheel { .. } | Event::Zoom(_) => self.down = None,
            Event::Copy | Event::Cut | Event::Paste(_) | Event::WindowFocused(_) => self.down = None,
            _ => {}
        }
        None
    }
}

/// Whether a key has a meaning of its own that must stay.
pub fn is_reserved(key: Key) -> bool {
    use Key::*;
    matches!(key, Escape | Tab | CapsLock | NumLock | ScrollLock | PrintScreen | Fn | Copy | Cut | Paste)
}

/// The keys that differ from the usual ones.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, Vec<String>>", into = "BTreeMap<String, Vec<String>>")]
pub struct Keys(Vec<(Action, Vec<Combo>)>);

impl From<BTreeMap<String, Vec<String>>> for Keys {
    /// Leaves out what this version doesn't know.
    fn from(saved: BTreeMap<String, Vec<String>>) -> Keys {
        let read = |action: Action| {
            let combos = saved.get(&action.id())?.iter().map(|text| Combo::from_text(text));
            Some((action, combos.collect::<Option<Vec<Combo>>>()?))
        };
        Keys(Action::all().filter_map(read).collect())
    }
}

impl From<Keys> for BTreeMap<String, Vec<String>> {
    fn from(keys: Keys) -> Self {
        let text = |combo: &Combo| combo.with_held(combo.key.name());
        keys.0.iter().map(|(action, combos)| (action.id(), combos.iter().map(text).collect())).collect()
    }
}

impl Keys {
    pub fn of(&self, action: Action) -> Vec<Combo> {
        let changed = self.0.iter().find(|(a, _)| *a == action);
        // a usual key can be taken already in settings from an older version
        let is_free = |combo: &Combo| !self.0.iter().any(|(_, combos)| combos.contains(combo));
        let usual = || action.usual_keys().into_iter().filter(is_free).collect();
        changed.map_or_else(usual, |(_, combos)| combos.clone())
    }

    /// The first key of an action, or nothing if it has none.
    pub fn label(&self, action: Action) -> String {
        self.of(action).first().map(|c| c.label()).unwrap_or_default()
    }

    /// The name of a button with its key, such as "Keep (K)".
    pub fn tip(&self, text: &str, action: Action) -> String {
        match self.label(action) {
            key if key.is_empty() => text.to_owned(),
            key => format!("{text} ({key})"),
        }
    }

    fn owner(&self, combo: Combo) -> Option<Action> {
        Action::all().find(|action| self.of(*action).contains(&combo))
    }

    /// What pressing these keys does.
    pub fn find(&self, combo: Combo) -> Option<Action> {
        // with Shift held, a key does the same unless it is set otherwise
        self.owner(combo).or_else(|| self.owner(Combo { shift: false, ..combo }))
    }

    /// Another action that has these keys already.
    pub fn taken_by(&self, combo: Combo, action: Action) -> Option<Action> {
        self.owner(combo).filter(|owner| *owner != action)
    }

    /// Gives an action new keys, and takes them from any other.
    pub fn set(&mut self, action: Action, combos: &[Combo]) {
        for combo in combos {
            while let Some(other) = self.taken_by(*combo, action) {
                let left = self.of(other).into_iter().filter(|c| c != combo).collect();
                self.put(other, left);
            }
        }
        self.put(action, combos.to_vec());
    }

    /// Goes back to the usual keys, and takes them from any other action.
    pub fn reset(&mut self, action: Action) {
        self.set(action, &action.usual_keys());
    }

    pub fn is_changed(&self, action: Action) -> bool {
        self.0.iter().any(|(a, _)| *a == action)
    }

    /// The changed keys of these actions only.
    pub fn only(&self, actions: &[Action]) -> Keys {
        Keys(self.0.iter().filter(|(action, _)| actions.contains(action)).cloned().collect())
    }

    /// Adds changed keys, except for actions that have some already.
    pub fn add(&mut self, other: &Keys) {
        for (action, combos) in &other.0 {
            if !self.is_changed(*action) {
                self.0.push((*action, combos.clone()));
            }
        }
    }

    pub fn is_any_changed(&self) -> bool {
        !self.0.is_empty()
    }

    fn put(&mut self, action: Action, combos: Vec<Combo>) {
        self.0.retain(|(a, _)| *a != action);
        if combos != action.usual_keys() {
            self.0.push((action, combos));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: Combo = Combo::of(Key::V);

    #[test]
    fn no_key_is_used_twice() {
        let mut seen: Vec<Combo> = Vec::new();
        for combo in Action::all().flat_map(Action::usual_keys) {
            assert!(!seen.contains(&combo), "{combo:?}");
            seen.push(combo);
        }
    }

    #[test]
    fn a_key_moves_to_its_new_action() {
        let mut keys = Keys::default();
        let p = Combo::of(Key::P);
        assert_eq!(keys.taken_by(p, Action::Color(Tag::Pink)), Some(Action::Keep));
        keys.set(Action::Color(Tag::Pink), &[p]);
        assert_eq!(keys.find(p), Some(Action::Color(Tag::Pink)));
        assert_eq!(keys.label(Action::Keep), "K");
        keys.set(Action::Reject, &[Combo::of(Key::K)]);
        assert_eq!((keys.label(Action::Keep), keys.tip("Keep", Action::Keep)), (String::new(), "Keep".into()));

        keys.reset(Action::Keep);
        assert_eq!(keys.tip("Keep", Action::Keep), "Keep (K)");
        assert!(keys.of(Action::Reject).is_empty() && keys.of(Action::Color(Tag::Pink)).is_empty());
        keys.reset(Action::Reject);
        assert!(!keys.is_any_changed());
    }

    #[test]
    fn a_new_action_leaves_keys_from_older_versions_alone() {
        let mut keys: Keys = serde_json::from_str(r#"{"Keep":["S"]}"#).unwrap();
        assert_eq!((keys.find(Combo::of(Key::S)), keys.label(Action::SendTo)), (Some(Action::Keep), String::new()));
        keys.set(Action::MarkingBar, &[V]);
        let new = keys.only(&Action::NEW);
        let mut older: Keys = serde_json::from_str(r#"{"Keep":["S"]}"#).unwrap();
        older.add(&new);
        assert_eq!(older, keys);
    }

    #[test]
    fn shift_matters_only_when_it_is_set() {
        let mut keys = Keys::default();
        let shift_k = Combo::pressed(Key::K, Modifiers::SHIFT);
        assert_eq!(keys.find(shift_k), Some(Action::Keep));
        keys.set(Action::Data, &[shift_k]);
        assert_eq!(keys.find(shift_k), Some(Action::Data));
        assert_eq!(keys.find(Combo::of(Key::K)), Some(Action::Keep));
        assert_eq!(keys.find(Combo::pressed(Key::Questionmark, Modifiers::SHIFT)), Some(Action::Shortcuts));
        assert_eq!(keys.find(Combo::pressed(Key::K, Modifiers::CTRL)), None);
    }

    #[test]
    fn right_ctrl_is_a_key_of_its_own() {
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
        };
        let taps = |events: &[Event]| {
            let mut taps = Taps::default();
            events.iter().filter_map(|e| taps.next(e)).collect::<Vec<_>>()
        };
        let (down, up) = (key(Key::ControlRight, true), key(Key::ControlRight, false));
        assert_eq!(taps(&[down.clone(), up.clone()]), [Key::ControlRight]);
        assert_eq!(taps(&[down.clone(), key(Key::A, true), key(Key::A, false), up.clone()]), []);
        assert_eq!(taps(&[down, Event::Copy, up]), []);
        // as Windows reports the right Alt key of many keyboards
        let alt_gr =
            [(Key::ControlLeft, true), (Key::AltRight, true), (Key::ControlLeft, false), (Key::AltRight, false)];
        assert_eq!(taps(&alt_gr.map(|(k, pressed)| key(k, pressed))), [Key::AltRight]);

        let mut keys = Keys::default();
        let right = Combo::tapped(Key::ControlRight);
        keys.set(Action::Magnify, &[right]);
        assert_eq!((keys.find(right), keys.find(Combo::tapped(Key::ControlLeft))), (Some(Action::Magnify), None));
        assert_eq!(keys.label(Action::Magnify), "Right Ctrl");
        let text = serde_json::to_string(&keys).unwrap();
        assert_eq!(serde_json::from_str::<Keys>(&text).unwrap(), keys);
    }

    #[test]
    fn keys_are_saved_and_read_again() {
        let mut keys = Keys::default();
        keys.set(Action::Keep, &[V, Combo { ctrl: true, alt: true, ..Combo::of(Key::Plus) }]);
        keys.set(Action::Stars(3), &[]);
        let text = serde_json::to_string(&keys).unwrap();
        assert_eq!(text, r#"{"Keep":["V","Ctrl+Alt+Plus"],"Stars(3)":[]}"#);
        assert_eq!(serde_json::from_str::<Keys>(&text).unwrap(), keys);
        for key in Key::ALL {
            assert_eq!(Combo::from_text(key.name()), Some(Combo::of(*key)));
        }
    }

    #[test]
    fn actions_are_found_by_name_and_by_key() {
        let keys = Keys::default();
        let find = |text: &str| -> Vec<Action> { Action::all().filter(|a| a.fits(text, &keys)).collect() };
        assert_eq!(find("z"), [Action::Magnify]);
        assert_eq!(find("Zoom"), [Action::Magnify]);
        assert_eq!(find("k"), [Action::Keep]);
        assert_eq!(find("ctrl o"), [Action::Browse]);
        assert_eq!(find("Ctrl"), [Action::SelectAll, Action::Browse]);
        assert_eq!(find("a"), [Action::Advance, Action::SelectAll]);
        assert_eq!(find("s"), [Action::SendTo]);
        assert_eq!(find("red tag"), [Action::Color(Tag::Red)]);
        assert_eq!(find("pgdn"), [Action::PageDown]);
        assert_eq!(find("?"), [Action::Shortcuts]);
        assert!(find("banana").is_empty() && find("+").is_empty());
        assert_eq!(find(" ").len(), Action::all().count());
    }
}
