//! What a person can put on a photo while culling.

use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flag {
    Keep,
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tag {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
}

impl Tag {
    pub const ALL: [Tag; 7] = [Tag::Red, Tag::Orange, Tag::Yellow, Tag::Green, Tag::Blue, Tag::Pink, Tag::Purple];

    /// Also the text both Lightroom and Capture One save.
    pub fn name(self) -> &'static str {
        match self {
            Tag::Red => "Red",
            Tag::Orange => "Orange",
            Tag::Yellow => "Yellow",
            Tag::Green => "Green",
            Tag::Blue => "Blue",
            Tag::Pink => "Pink",
            Tag::Purple => "Purple",
        }
    }

    pub fn from_name(name: &str) -> Option<Tag> {
        Tag::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Capture One reads its color tags from this number, not from the name.
    /// The numbers are those its users found in the files it writes.
    pub fn urgency(self) -> u8 {
        match self {
            Tag::Red => 1,
            Tag::Green => 2,
            Tag::Blue => 3,
            Tag::Pink => 4,
            Tag::Purple => 5,
            Tag::Orange => 6,
            Tag::Yellow => 7,
        }
    }

    pub fn from_urgency(urgency: u8) -> Option<Tag> {
        Tag::ALL.into_iter().find(|t| t.urgency() == urgency)
    }

    pub fn color(self) -> Color32 {
        match self {
            Tag::Red => Color32::from_rgb(0xe5, 0x48, 0x4d),
            Tag::Orange => Color32::from_rgb(0xf5, 0x83, 0x2a),
            Tag::Yellow => Color32::from_rgb(0xf5, 0xc5, 0x18),
            Tag::Green => Color32::from_rgb(0x3f, 0xb9, 0x50),
            Tag::Blue => Color32::from_rgb(0x4c, 0x8d, 0xff),
            Tag::Pink => Color32::from_rgb(0xf4, 0x72, 0xb6),
            Tag::Purple => Color32::from_rgb(0x9a, 0x5c, 0xf5),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub flag: Option<Flag>,
    pub stars: u8,
    pub tag: Option<Tag>,
    pub keywords: Vec<String>,
}

pub fn same_keyword(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Marks {
    pub fn has_keyword(&self, word: &str) -> bool {
        self.keywords.iter().any(|k| same_keyword(k, word))
    }

    pub fn add_keyword(&mut self, word: &str) {
        if !self.has_keyword(word) {
            self.keywords.push(word.to_owned());
        }
    }

    pub fn remove_keyword(&mut self, word: &str) {
        self.keywords.retain(|k| !same_keyword(k, word));
    }

    /// These marks with whatever was changed between `from` and `to` changed
    /// here as well. What another program changed meanwhile stays.
    pub fn with_changes(&self, from: &Marks, to: &Marks) -> Marks {
        let mut out = self.clone();
        if from.flag != to.flag {
            out.flag = to.flag;
        }
        if from.stars != to.stars {
            out.stars = to.stars;
        }
        if from.tag != to.tag {
            out.tag = to.tag;
        }
        for word in from.keywords.iter().filter(|k| !to.has_keyword(k)) {
            out.remove_keyword(word);
        }
        for word in to.keywords.iter().filter(|k| !from.has_keyword(k)) {
            out.add_keyword(word);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_leave_other_edits_alone() {
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let from = Marks { stars: 2, keywords: words(&["kart", "old"]), ..Marks::default() };
        let to = Marks { stars: 4, keywords: words(&["kart", "New"]), ..Marks::default() };
        let disk = Marks { tag: Some(Tag::Blue), stars: 1, keywords: words(&["Old", "theirs"]), flag: None };
        let now = disk.with_changes(&from, &to);
        assert_eq!(now, Marks { tag: Some(Tag::Blue), stars: 4, keywords: words(&["theirs", "New"]), flag: None });
    }

    #[test]
    fn every_tag_has_its_own_number() {
        for tag in Tag::ALL {
            assert_eq!(Tag::from_urgency(tag.urgency()), Some(tag));
            assert_eq!(Tag::from_name(&tag.name().to_uppercase()), Some(tag));
        }
        assert_eq!(Tag::from_urgency(0), None);
    }
}
