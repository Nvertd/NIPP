//! Reads and changes marks in XMP, the format Lightroom and Capture One
//! exchange them in.
//!
//! | Mark | Field |
//! |---|---|
//! | Stars | `xmp:Rating` |
//! | Color tag | `xmp:Label` (Lightroom) and `photoshop:Urgency` (Capture One) |
//! | Keywords | `dc:subject` |
//! | Keep, reject | `xmpDM:pick` and `xmpDM:good` (Lightroom Classic 13.2 and later) |
//!
//! An existing packet is changed in place: everything that isn't one of these
//! fields stays exactly as another program wrote it.

use std::ops::Range;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::reader::NsReader;

use crate::develop::Swap;
use crate::marks::{Flag, Marks, Tag, same_keyword};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const DM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const LIGHTROOM: &str = "http://ns.adobe.com/lightroom/1.0/";

const EMPTY: &str = concat!(
    "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"NIPP\">\n",
    " <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
    "  <rdf:Description rdf:about=\"\">\n",
    "  </rdf:Description>\n",
    " </rdf:RDF>\n",
    "</x:xmpmeta>\n",
);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Rating,
    Label,
    Urgency,
    Pick,
    Good,
    Subject,
    Hierarchical,
    MetadataDate,
    Title,
}

const FIELDS: [(Field, &str, &str, &str); 9] = [
    (Field::Rating, XMP, "xmp", "Rating"),
    (Field::Label, XMP, "xmp", "Label"),
    (Field::Urgency, PHOTOSHOP, "photoshop", "Urgency"),
    (Field::Pick, DM, "xmpDM", "pick"),
    (Field::Good, DM, "xmpDM", "good"),
    (Field::Subject, DC, "dc", "subject"),
    (Field::Hierarchical, LIGHTROOM, "lr", "hierarchicalSubject"),
    (Field::MetadataDate, XMP, "xmp", "MetadataDate"),
    (Field::Title, DC, "dc", "title"),
];

fn field_of(namespace: &ResolveResult, name: &[u8]) -> Option<Field> {
    let ResolveResult::Bound(Namespace(uri)) = namespace else { return None };
    FIELDS.iter().find(|(_, u, _, n)| u.as_bytes() == *uri && n.as_bytes() == name).map(|f| f.0)
}

/// Where one of our fields is, and what it holds.
struct Found {
    field: Field,
    values: Vec<String>,
    place: Place,
}

enum Place {
    /// An element, including the space before it.
    Element(Range<usize>),
    /// An attribute of the description with this number.
    Attribute(usize, String),
}

struct Description {
    tag: Range<usize>,
    empty: bool,
    /// Prefixes that can be used in it, with what they stand for.
    prefixes: Vec<(String, String)>,
}

struct Packet<'a> {
    text: &'a str,
    found: Vec<Found>,
    descriptions: Vec<Description>,
}

fn problem(e: impl std::fmt::Display) -> String {
    format!("its XMP data is damaged ({e})")
}

fn scan(text: &str) -> Result<Packet<'_>, String> {
    let mut reader = NsReader::from_str(text);
    let mut packet = Packet { text, found: Vec::new(), descriptions: Vec::new() };
    let mut path: Vec<(bool, String)> = Vec::new(); // is it in the RDF namespace, name
    let mut open: Option<(usize, Found)> = None; // depth of the field being read
    let mut space = None; // where the space before the next tag starts

    loop {
        let start = reader.buffer_position() as usize;
        let (namespace, event) = reader.read_resolved_event().map_err(problem)?;
        let is_rdf = namespace == ResolveResult::Bound(Namespace(RDF.as_bytes()));
        let field = match &event {
            Event::Start(e) | Event::Empty(e) => field_of(&namespace, e.local_name().as_ref()),
            _ => None,
        };
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                let end = reader.buffer_position() as usize;
                let in_rdf = path.last().is_some_and(|(rdf, n)| *rdf && n == "RDF");
                let in_description = path.len() >= 2
                    && path[path.len() - 2] == (true, "RDF".into())
                    && path[path.len() - 1] == (true, "Description".into());
                if in_rdf && is_rdf && name == "Description" {
                    read_description(&reader, &e, start..end, empty, &mut packet)?;
                } else if let (true, Some(field), None) = (in_description, field, &open) {
                    let from = space.unwrap_or(start);
                    let found = Found { field, values: Vec::new(), place: Place::Element(from..end) };
                    if empty { packet.found.push(found) } else { open = Some((path.len(), found)) }
                } else if let Some((_, found)) = &mut open
                    && is_rdf
                    && name == "li"
                {
                    found.values.push(String::new());
                }
                if !empty {
                    path.push((is_rdf, name));
                }
                space = None;
            }
            Event::End(_) => {
                path.pop();
                if let Some((_, mut found)) = open.take_if(|(depth, _)| *depth == path.len()) {
                    if let Place::Element(range) = &mut found.place {
                        range.end = reader.buffer_position() as usize;
                    }
                    packet.found.push(found);
                }
                space = None;
            }
            Event::Text(t) => {
                let part = t.decode().map_err(problem)?;
                space = part.trim().is_empty().then_some(start);
                push_text(&mut open, &path, &part);
            }
            Event::CData(t) => push_text(&mut open, &path, &t.decode().map_err(problem)?),
            Event::GeneralRef(r) => {
                let resolved = match r.resolve_char_ref().map_err(problem)? {
                    Some(c) => c.to_string(),
                    None => {
                        let name = r.decode().map_err(problem)?;
                        quick_xml::escape::resolve_predefined_entity(&name)
                            .ok_or_else(|| problem(format!("unknown name &{name};")))?
                            .to_owned()
                    }
                };
                push_text(&mut open, &path, &resolved);
            }
            Event::Eof => break,
            _ => space = None,
        }
    }
    if !path.is_empty() || packet.descriptions.is_empty() {
        return Err(problem("it has no complete description"));
    }
    for found in &mut packet.found {
        for value in &mut found.values {
            *value = value.trim().to_owned();
        }
        found.values.retain(|v| !v.is_empty());
    }
    Ok(packet)
}

/// Adds text to the field being read. In a list only the items count.
fn push_text(open: &mut Option<(usize, Found)>, path: &[(bool, String)], text: &str) {
    let Some((depth, found)) = open else { return };
    if path.len() == *depth + 1 {
        match found.values.first_mut() {
            Some(value) => value.push_str(text),
            None => found.values.push(text.to_owned()),
        }
    } else if path.last().is_some_and(|(rdf, n)| *rdf && n == "li")
        && let Some(value) = found.values.last_mut()
    {
        value.push_str(text);
    }
}

fn read_description(
    reader: &NsReader<&[u8]>,
    e: &BytesStart,
    tag: Range<usize>,
    empty: bool,
    packet: &mut Packet,
) -> Result<(), String> {
    let index = packet.descriptions.len();
    for attribute in e.attributes() {
        let attribute = attribute.map_err(problem)?;
        let (namespace, name) = reader.resolver().resolve_attribute(attribute.key);
        if let Some(field) = field_of(&namespace, name.as_ref()) {
            let raw = std::str::from_utf8(&attribute.value).map_err(problem)?;
            let value = quick_xml::escape::unescape(raw).map_err(problem)?.trim().to_owned();
            let key = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
            packet.found.push(Found { field, values: vec![value], place: Place::Attribute(index, key) });
        }
    }
    let prefixes = FIELDS
        .iter()
        .filter_map(|(_, _, prefix, _)| {
            let probe = format!("{prefix}:x");
            match reader.resolver().resolve_element(quick_xml::name::QName(probe.as_bytes())).0 {
                ResolveResult::Bound(Namespace(uri)) => {
                    Some((prefix.to_string(), String::from_utf8_lossy(uri).into_owned()))
                }
                _ => None,
            }
        })
        .collect();
    packet.descriptions.push(Description { tag, empty, prefixes });
    Ok(())
}

impl Packet<'_> {
    fn values(&self, field: Field) -> Option<&[String]> {
        self.found.iter().find(|f| f.field == field).map(|f| f.values.as_slice())
    }

    fn value(&self, field: Field) -> Option<&str> {
        self.values(field)?.first().map(String::as_str)
    }

    fn rating(&self) -> Option<i32> {
        self.value(Field::Rating)?.parse::<f32>().ok().map(|v| v.round() as i32)
    }

    fn marks(&self) -> Marks {
        let rating = self.rating().unwrap_or(0);
        let pick = self.value(Field::Pick).and_then(|v| v.parse::<i32>().ok());
        let flag = match (pick, self.value(Field::Good)) {
            (Some(1), _) => Some(Flag::Keep),
            (Some(-1), _) => Some(Flag::Reject),
            (Some(_), _) => None,
            (None, Some(good)) if good.eq_ignore_ascii_case("true") => Some(Flag::Keep),
            (None, Some(good)) if good.eq_ignore_ascii_case("false") => Some(Flag::Reject),
            // Bridge's way to reject a photo
            _ if rating == -1 => Some(Flag::Reject),
            _ => None,
        };
        let urgency = || self.value(Field::Urgency)?.parse().ok().and_then(Tag::from_urgency);
        let tag = match self.value(Field::Label) {
            Some(label) => Tag::from_name(label).or_else(urgency),
            None => urgency(),
        };
        let mut marks = Marks { flag, stars: rating.clamp(0, 5) as u8, tag, keywords: Vec::new() };
        for word in self.values(Field::Subject).unwrap_or_default() {
            marks.add_keyword(word);
        }
        marks
    }
}

/// XMP is UTF-8, sometimes after a byte order mark or followed by zeros.
fn text_of(packet: &[u8]) -> Result<&str, String> {
    let packet = packet.strip_prefix(b"\xef\xbb\xbf").unwrap_or(packet);
    let end = packet.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    std::str::from_utf8(&packet[..end]).map_err(problem)
}

#[cfg(test)]
pub fn read(packet: &[u8]) -> Result<Marks, String> {
    read_with_title(packet).map(|(marks, _)| marks)
}

/// The marks, and the title that another program gave the photo.
pub fn read_with_title(packet: &[u8]) -> Result<(Marks, String), String> {
    let packet = scan(text_of(packet)?)?;
    Ok((packet.marks(), packet.value(Field::Title).unwrap_or_default().to_owned()))
}

/// The packet with the changes from `from` to `to` made in it, and the marks
/// it then holds. Returns None if there is nothing to change. `now` is the
/// time to note as the last change, such as "2026-12-27T16:24:25Z".
pub fn update(packet: Option<&[u8]>, from: &Marks, to: &Marks, now: &str) -> Result<Option<(String, Marks)>, String> {
    let text = match packet {
        Some(packet) if !packet.iter().all(|b| b.is_ascii_whitespace() || *b == 0) => text_of(packet)?,
        _ => EMPTY,
    };
    let packet = scan(text)?;
    let old = packet.marks();
    let new = old.with_changes(from, to);
    if new == old {
        return Ok(None);
    }

    let mut set: Vec<(Field, Option<Vec<String>>)> = Vec::new();
    let one = |v: String| Some(vec![v]);
    let was_rejected_by_rating = packet.rating() == Some(-1);
    if new.stars != old.stars || (was_rejected_by_rating && new.flag != Some(Flag::Reject)) {
        set.push((Field::Rating, one(new.stars.to_string())));
    }
    if new.flag != old.flag || (was_rejected_by_rating && new.stars != old.stars) {
        let (pick, good) = match new.flag {
            Some(Flag::Keep) => ("1", one("true".into())),
            Some(Flag::Reject) => ("-1", one("false".into())),
            None => ("0", None),
        };
        set.push((Field::Pick, one(pick.into())));
        set.push((Field::Good, good));
    }
    if new.tag != old.tag {
        set.push((Field::Label, new.tag.and_then(|t| one(t.name().into()))));
        set.push((Field::Urgency, one(new.tag.map_or(0, Tag::urgency).to_string())));
    }
    if new.keywords != old.keywords {
        set.push((Field::Subject, (!new.keywords.is_empty()).then(|| new.keywords.clone())));
        // Lightroom's keywords with their parents, as "animal|bird"
        if let Some(paths) = packet.values(Field::Hierarchical) {
            let removed = |path: &String| {
                let word = path.rsplit('|').next().unwrap_or(path);
                old.has_keyword(word) && !new.keywords.iter().any(|k| same_keyword(k, word))
            };
            let left: Vec<String> = paths.iter().filter(|p| !removed(p)).cloned().collect();
            if left.len() != paths.len() {
                set.push((Field::Hierarchical, (!left.is_empty()).then_some(left)));
            }
        }
    }
    set.push((Field::MetadataDate, one(now.into())));

    let out = apply(&packet, &set);
    // never hand out something that can't be read back
    let written = scan(&out)?.marks();
    if written != new {
        return Err(problem("it could not be changed safely"));
    }
    Ok(Some((out, new)))
}

fn apply(packet: &Packet, set: &[(Field, Option<Vec<String>>)]) -> String {
    let is_set = |field: Field| set.iter().any(|(f, _)| *f == field);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut dropped: Vec<(usize, &str)> = Vec::new();
    for found in packet.found.iter().filter(|f| is_set(f.field)) {
        match &found.place {
            Place::Element(range) => edits.push((range.clone(), String::new())),
            Place::Attribute(description, key) => dropped.push((*description, key)),
        }
    }

    let first = &packet.descriptions[0];
    let mut declare: Vec<(&str, &str)> = Vec::new();
    let mut elements = String::new();
    for (field, values) in set {
        let Some(values) = values else { continue };
        let (_, uri, prefix, name) = FIELDS.iter().find(|f| f.0 == *field).expect("all fields are listed");
        let mut own = String::new();
        match first.prefixes.iter().find(|(p, _)| p == prefix) {
            Some((_, bound)) if bound == uri => {}
            Some(_) => own = format!(" xmlns:{prefix}=\"{uri}\""), // stands for something else here
            None if declare.contains(&(prefix, uri)) => {}
            None => declare.push((prefix, uri)),
        }
        let body = match field {
            Field::Subject | Field::Hierarchical => {
                let items: String = values
                    .iter()
                    .map(|v| format!("\n     <rdf:li>{}</rdf:li>", quick_xml::escape::escape(v.as_str())))
                    .collect();
                format!("\n    <rdf:Bag>{items}\n    </rdf:Bag>\n   ")
            }
            _ => quick_xml::escape::escape(values[0].as_str()).into_owned(),
        };
        elements.push_str(&format!("\n   <{prefix}:{name}{own}>{body}</{prefix}:{name}>"));
    }

    for (index, description) in packet.descriptions.iter().enumerate() {
        let drop: Vec<&str> = dropped.iter().filter(|(d, _)| *d == index).map(|(_, k)| *k).collect();
        if index > 0 && drop.is_empty() {
            continue;
        }
        let declare = if index == 0 { declare.as_slice() } else { &[] };
        let mut tag = rebuild_tag(&packet.text[description.tag.clone()], &drop, declare);
        if index == 0 {
            tag.push('>');
            tag.push_str(&elements);
            if description.empty {
                let name = tag[1..].split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or_default();
                let close = format!("\n  </{name}>");
                tag.push_str(&close);
            }
        } else {
            tag.push_str(if description.empty { "/>" } else { ">" });
        }
        edits.push((description.tag.clone(), tag));
    }

    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(packet.text.len() + elements.len() + 256);
    let mut at = 0;
    for (range, replacement) in edits {
        out.push_str(&packet.text[at..range.start]);
        out.push_str(&replacement);
        at = range.end;
    }
    out.push_str(&packet.text[at..]);
    out
}

// ---- what NIPP did

/// NIPP's own fields, and the standard ones for a file's history.
const NIPP: &str = "https://github.com/nvertd/nipp/xmp/1.0/";
const MEDIA: &str = "http://ns.adobe.com/xap/1.0/mm/";
const EVENT: &str = "http://ns.adobe.com/xap/1.0/sType/ResourceEvent#";

/// How NIPP made a file, as the file says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Made {
    pub swap: Option<Swap>,
    /// How the white balance was chosen, and its factors for red, green and blue.
    pub balance: String,
    pub factors: Option<[f32; 3]>,
    /// The name of the photo it was made from.
    pub original: String,
    pub version: String,
    /// NIPP's lines in the history.
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub when: String,
    pub program: String,
    pub what: String,
}

const FACTORS: [&str; 3] = ["WhiteBalanceRed", "WhiteBalanceGreen", "WhiteBalanceBlue"];

/// Adds what NIPP did to a packet that NIPP wrote, or to a new one.
pub fn with_made(packet: Option<Vec<u8>>, made: &Made) -> Vec<u8> {
    let text = packet.and_then(|p| String::from_utf8(p).ok()).unwrap_or_else(|| EMPTY.to_owned());
    let mut own = String::new();
    let mut add = |prefix: &str, name: &str, value: &str, space: &str| {
        if !value.is_empty() {
            let value = quick_xml::escape::escape(value);
            own.push_str(&format!("\n{space}<{prefix}:{name}>{value}</{prefix}:{name}>"));
        }
    };
    add("nipp", "ChannelSwap", made.swap.map_or("", Swap::code), "   ");
    add("nipp", "WhiteBalance", &made.balance, "   ");
    for (name, factor) in FACTORS.iter().zip(made.factors.into_iter().flatten()) {
        add("nipp", name, &format!("{factor:.4}"), "   ");
    }
    add("nipp", "OriginalFileName", &made.original, "   ");
    add("nipp", "Version", &made.version, "   ");
    if !made.steps.is_empty() {
        own.push_str("\n   <xmpMM:History>\n    <rdf:Seq>");
        for step in &made.steps {
            own.push_str("\n     <rdf:li rdf:parseType=\"Resource\">");
            let parts = [("action", "converted"), ("when", &step.when), ("softwareAgent", &step.program)];
            for (name, value) in parts.into_iter().chain([("parameters", step.what.as_str())]) {
                let value = quick_xml::escape::escape(value);
                own.push_str(&format!("\n      <stEvt:{name}>{value}</stEvt:{name}>"));
            }
            own.push_str("\n     </rdf:li>");
        }
        own.push_str("\n    </rdf:Seq>\n   </xmpMM:History>");
    }
    let spaces = [("rdf", RDF), ("nipp", NIPP), ("xmpMM", MEDIA), ("stEvt", EVENT)];
    let spaces: String = spaces.iter().map(|(prefix, uri)| format!("\n    xmlns:{prefix}=\"{uri}\"")).collect();
    let part = format!("<rdf:Description rdf:about=\"\"{spaces}>{own}\n  </rdf:Description>\n ");
    let Some(end) = text.rfind("</rdf:RDF>") else { return text.into_bytes() };
    let (before, after) = text.split_at(end);
    format!("{before} {part}{after}").into_bytes()
}

/// What NIPP noted in a file, also after another program wrote it anew.
pub fn read_made(packet: &[u8]) -> Option<Made> {
    let text = text_of(packet).ok()?;
    if !text.contains(NIPP) {
        return None;
    }
    let mut reader = NsReader::from_str(text);
    let mut made = Made::default();
    let mut factors = [None; 3];
    // what the text belongs to
    let mut open: Option<(bool, String)> = None;
    let mut value = String::new();
    let mut in_history = false;
    let mut set = |made: &mut Made, is_own: bool, name: &str, value: &str| {
        let value = value.trim();
        if is_own {
            match name {
                "ChannelSwap" => made.swap = Swap::from_code(value),
                "WhiteBalance" => made.balance = value.to_owned(),
                "OriginalFileName" => made.original = value.to_owned(),
                "Version" => made.version = value.to_owned(),
                _ => {
                    if let Some(i) = FACTORS.iter().position(|f| *f == name) {
                        factors[i] = value.parse::<f32>().ok().filter(|v| v.is_finite());
                    }
                }
            }
        } else if let Some(step) = made.steps.last_mut() {
            match name {
                "when" => step.when = value.to_owned(),
                "softwareAgent" => step.program = value.to_owned(),
                "parameters" => step.what = value.to_owned(),
                _ => {}
            }
        }
    };
    let bound = |namespace: &ResolveResult, uri: &str| *namespace == ResolveResult::Bound(Namespace(uri.as_bytes()));
    loop {
        let (namespace, event) = reader.read_resolved_event().ok()?;
        let (is_own, is_event) = (bound(&namespace, NIPP), bound(&namespace, EVENT));
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                let is_empty = matches!(event, Event::Empty(_));
                if bound(&namespace, MEDIA) && name == "History" {
                    in_history = !is_empty;
                } else if in_history && bound(&namespace, RDF) && name == "li" {
                    made.steps.push(Step::default());
                }
                for attribute in e.attributes().flatten() {
                    let (namespace, name) = reader.resolver().resolve_attribute(attribute.key);
                    let (is_own, is_event) = (bound(&namespace, NIPP), bound(&namespace, EVENT) && in_history);
                    if is_own || is_event {
                        let raw = String::from_utf8_lossy(&attribute.value).into_owned();
                        let value = quick_xml::escape::unescape(&raw).ok()?;
                        set(&mut made, is_own, &String::from_utf8_lossy(name.as_ref()), &value);
                    }
                }
                value.clear();
                open = ((is_own || is_event && in_history) && !is_empty).then_some((is_own, name));
            }
            Event::Text(t) => value.push_str(&t.decode().ok()?),
            Event::CData(t) => value.push_str(&t.decode().ok()?),
            Event::GeneralRef(r) => match r.resolve_char_ref().ok()? {
                Some(c) => value.push(c),
                None => value.push_str(quick_xml::escape::resolve_predefined_entity(&r.decode().ok()?)?),
            },
            Event::End(e) => {
                if let Some((is_own, name)) = open.take() {
                    set(&mut made, is_own, &name, &value);
                } else if e.local_name().as_ref() == b"History" {
                    in_history = false;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    made.steps.retain(|s| s.program.starts_with("NIPP"));
    if let [Some(r), Some(g), Some(b)] = factors {
        made.factors = Some([r, g, b]);
    }
    (made != Made::default()).then_some(made)
}

/// A start tag without its end, minus some attributes and plus some prefixes.
fn rebuild_tag(tag: &str, drop: &[&str], declare: &[(&str, &str)]) -> String {
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/').trim_end();
    let name_len = inner.find(char::is_whitespace).unwrap_or(inner.len());
    let e = BytesStart::from_content(inner, name_len);
    let mut out = format!("<{}", &inner[..name_len]);
    for attribute in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
        if drop.contains(&key.as_str()) {
            continue;
        }
        let value = String::from_utf8_lossy(&attribute.value);
        let quote = if value.contains('"') { '\'' } else { '"' };
        out.push_str(&format!("\n    {key}={quote}{value}{quote}"));
    }
    for (prefix, uri) in declare {
        out.push_str(&format!("\n    xmlns:{prefix}=\"{uri}\""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-27T10:00:00Z";

    #[test]
    fn what_was_done_comes_back() {
        let step = |what: &str| Step { when: NOW.into(), program: "NIPP 1.0.0 Alpha 21.1".into(), what: what.into() };
        let made = Made {
            swap: Some(Swap::Forward),
            balance: "Manual".into(),
            factors: Some([1.25, 1.0, 0.5]),
            original: "A & B <1>.ARW".into(),
            version: "1.0.0 Alpha 21.1".into(),
            steps: vec![step("Rotate R→G→B→R"), step("two")],
        };
        let alone = with_made(None, &made);
        assert_eq!(read_made(&alone), Some(made.clone()));
        assert_eq!(read(&alone).unwrap(), Marks::default());
        // together with marks, also when they change later
        let marked = marks(Some(Flag::Keep), 4, None, &["x"]);
        let text = update(None, &Marks::default(), &marked, NOW).unwrap().unwrap().0;
        let both = with_made(Some(text.into_bytes()), &made);
        assert_eq!((read(&both).unwrap(), read_made(&both)), (marked.clone(), Some(made.clone())));
        let less = marks(None, 1, None, &[]);
        let (text, now) = update(Some(&both), &marked, &less, NOW).unwrap().unwrap();
        assert_eq!((now, read_made(text.as_bytes())), (less, Some(made)));
        assert_eq!(read_made(LIGHTROOM_FILE.as_bytes()), None);
    }

    #[test]
    fn what_was_done_is_found_as_other_programs_write_it() {
        let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:n="https://github.com/nvertd/nipp/xmp/1.0/" n:ChannelSwap="GB_Swapped"
             xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/" xmlns:e="http://ns.adobe.com/xap/1.0/sType/ResourceEvent#">
             <xmpMM:History><rdf:Seq><rdf:li e:action="saved" e:softwareAgent="Other"/>
             <rdf:li e:softwareAgent="NIPP 1" e:when="now"/></rdf:Seq></xmpMM:History>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let made = read_made(packet.as_bytes()).unwrap();
        assert_eq!((made.swap, made.steps.len(), made.steps[0].when.as_str()), (Some(Swap::GreenBlue), 1, "now"));
    }

    fn marks(flag: Option<Flag>, stars: u8, tag: Option<Tag>, keywords: &[&str]) -> Marks {
        Marks { flag, stars, tag, keywords: keywords.iter().map(|k| k.to_string()).collect() }
    }

    const LIGHTROOM_FILE: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
   xmp:Rating="2"
   xmp:Label="Blue"
   crs:Exposure2012="+0.35"
   crs:RawFileName='a "quoted" name'>
   <dc:subject>
    <rdf:Bag>
     <rdf:li>kart</rdf:li>
     <rdf:li>Tom &amp; Jerry</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>sport|kart</rdf:li>
     <rdf:li>people|Tom &amp; Jerry</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn a_new_file_holds_all_marks() {
        let to = marks(Some(Flag::Reject), 3, Some(Tag::Orange), &["kart <1>", "雨"]);
        let (text, now) = update(None, &Marks::default(), &to, NOW).unwrap().unwrap();
        assert_eq!(now, to);
        assert_eq!(read(text.as_bytes()).unwrap(), to);
        for part in
            ["<xmp:Rating>3<", "<xmp:Label>Orange<", "<photoshop:Urgency>6<", "<xmpDM:pick>-1<", "kart &lt;1&gt;"]
        {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn other_programs_settings_stay() {
        let old = read(LIGHTROOM_FILE.as_bytes()).unwrap();
        assert_eq!(old, marks(None, 2, Some(Tag::Blue), &["kart", "Tom & Jerry"]));
        let to = marks(Some(Flag::Keep), 5, None, &["Tom & Jerry", "final"]);
        let (text, _) = update(Some(LIGHTROOM_FILE.as_bytes()), &old, &to, NOW).unwrap().unwrap();
        assert_eq!(read(text.as_bytes()).unwrap(), to);
        for part in [
            "crs:Exposure2012=\"+0.35\"",
            "crs:RawFileName='a \"quoted\" name'",
            "<crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li></rdf:Seq></crs:ToneCurvePV2012>",
            "<rdf:li>people|Tom &amp; Jerry</rdf:li>",
            "<photoshop:Urgency>0<",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!text.contains("sport|kart") && !text.contains("xmp:Label"));
        assert_eq!(text.matches("Rating").count(), 2); // one opening and one closing tag
    }

    #[test]
    fn nothing_is_written_without_a_change() {
        let old = read(LIGHTROOM_FILE.as_bytes()).unwrap();
        assert!(update(Some(LIGHTROOM_FILE.as_bytes()), &old, &old, NOW).unwrap().is_none());
    }

    #[test]
    fn changing_twice_does_not_pile_up() {
        let mut text = LIGHTROOM_FILE.to_owned();
        let mut last = read(text.as_bytes()).unwrap();
        for stars in [1, 4, 0, 5, 3] {
            let to = marks(None, stars, Tag::from_urgency(stars), &["a"]);
            text = update(Some(text.as_bytes()), &last, &to, NOW).unwrap().unwrap().0;
            last = to;
        }
        for name in ["<xmp:Rating", "<photoshop:Urgency", "<dc:subject", "<xmp:MetadataDate", "xmlns:photoshop"] {
            assert_eq!(text.matches(name).count(), 1, "{name} in {text}");
        }
    }

    #[test]
    fn other_prefixes_and_short_forms_are_understood() {
        // the oldest name for xmp, a one-tag description, and "dc" used for something else
        let text = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="other:"><rdf:Description rdf:about="" xmlns:xap="http://ns.adobe.com/xap/1.0/" xap:Rating="-1"/></rdf:RDF><?xpacket end="w"?>"#;
        let old = read(text.as_bytes()).unwrap();
        assert_eq!(old, marks(Some(Flag::Reject), 0, None, &[]));
        let to = marks(Some(Flag::Keep), 0, None, &["x"]);
        let (new, _) = update(Some(text.as_bytes()), &old, &to, NOW).unwrap().unwrap();
        assert_eq!(read(new.as_bytes()).unwrap(), to);
        assert!(new.starts_with("<?xpacket begin") && new.ends_with("<?xpacket end=\"w\"?>"));
        assert!(!new.contains("\"-1\""));
    }

    #[test]
    fn damaged_files_are_refused() {
        for text in ["<x:xmpmeta", "hello", "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>"] {
            let to = marks(None, 1, None, &[]);
            assert!(update(Some(text.as_bytes()), &Marks::default(), &to, NOW).is_err(), "{text}");
        }
    }

    #[test]
    fn camera_packets_with_padding_are_read() {
        let packet = b"<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/'><xmp:Rating>4</xmp:Rating></rdf:Description></rdf:RDF>\0\0";
        assert_eq!(read(packet).unwrap().stars, 4);
    }
}
