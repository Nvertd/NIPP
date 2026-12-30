//! Two trees for copying and moving: where the photos are, and what each
//! place will look like afterwards.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Align, Align2, Color32, Layout, Rect, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::cards;
use crate::facts::count;
use crate::file_page::badge_on;
use crate::going::{Going, Out};
use crate::icons::Icon;
use crate::loader::{Loader, Size};
use crate::names;
use crate::photo::{self, Photo};
use crate::places::Place;
use crate::shelves::{Shelves, key};
use crate::theme::{self, bold, palette, regular};

const ROW: f32 = 32.0;
const INDENT: f32 = 19.0;
/// More photos than this that are there already go into one line.
const FEW: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// In the left tree: stays, goes, or leaves its folder.
    Out,
    Goes,
    Leaves,
    /// In the right tree.
    New,
    There,
    Asks,
}

#[derive(Clone, Debug)]
struct Leaf {
    photo: Option<usize>,
    name: String,
    /// The endings of its other files, or its name before.
    small: String,
    note: String,
    kind: Kind,
    tick: Option<bool>,
}

#[derive(Clone, Debug, Default)]
struct Node {
    name: String,
    path: PathBuf,
    key: String,
    kids: BTreeMap<String, Node>,
    leaves: Vec<Leaf>,
    /// Photos sent from here, and those with a tick.
    sent: Vec<usize>,
    on: usize,
    /// Photos that go or arrive, that are there, that ask, that weren't sent.
    go: usize,
    old: usize,
    asks: usize,
    rest: usize,
    /// Whether the folder has to be made.
    is_new: bool,
    /// The open folder it stands for.
    place: Option<usize>,
}

impl Node {
    fn root(path: &Path) -> Node {
        Node { name: path.display().to_string(), path: path.to_owned(), key: key(path), ..Node::default() }
    }

    /// The folder for this path, made on the way. `add` counts in each.
    fn put(&mut self, dir: &Path, add: &dyn Fn(&mut Node)) -> &mut Node {
        add(self);
        let mut node = self;
        let inside = dir.strip_prefix(&node.path).unwrap_or(Path::new("")).to_owned();
        for part in inside.components() {
            let name = part.as_os_str().to_string_lossy().into_owned();
            let path = node.path.join(&name);
            let kid = node.kids.entry(name.to_lowercase());
            node = kid.or_insert_with(|| Node { key: key(&path), name, path, ..Node::default() });
            add(node);
        }
        node
    }

    /// Opens all folders on the way to a photo.
    fn reveal(&self, photo: usize, side: &str, open: &mut HashMap<String, bool>) -> bool {
        let leaf = self.leaves.iter().find(|l| l.photo == Some(photo));
        let found = leaf.is_some() | self.kids.values().any(|kid| kid.reveal(photo, side, open));
        if found {
            open.insert(format!("{side}{}", self.key), true);
        }
        if leaf.is_some_and(|l| l.kind == Kind::There) {
            open.insert(format!("{side}{}#", self.key), true);
        }
        found
    }
}

enum Line<'a> {
    Folder(usize, &'a Node, bool),
    /// The photos that are there already, in one line.
    Group(usize, String, usize, bool),
    Photo(usize, &'a Leaf),
}

#[derive(Default)]
pub struct Trees {
    open: HashMap<String, bool>,
    /// The photo that was clicked.
    pub cur: Option<usize>,
    /// Whether each side still has to scroll to it.
    scrolls: [bool; 2],
    from: Vec<Node>,
    to: Vec<Result<Node, String>>,
}

/// What the trees are drawn with.
pub struct Tools<'a> {
    pub photos: &'a [Photo],
    pub loader: &'a mut Loader,
    pub places: &'a [Arc<Place>],
}

impl Trees {
    pub fn forget(&mut self) {
        self.open.clear();
        self.cur = None;
    }

    /// Makes both trees for these photos.
    pub fn build(
        &mut self,
        going: &Going,
        is_move: bool,
        is_making: bool,
        photos: &[Photo],
        live: &[usize],
        places: &[Arc<Place>],
        open: &HashMap<String, usize>,
        shelves: &mut Shelves,
    ) {
        let sent: HashSet<usize> = going.rows.iter().map(|r| r.photo).collect();
        let mut roots: Vec<Node> = places
            .iter()
            .map(|place| Node { place: Some(place.index), ..Node::root(&place.path) })
            .collect();
        let at = |photo: &Photo| photo.place.index.min(places.len().saturating_sub(1));
        let is_empty = roots.is_empty();
        for id in live.iter().filter(|i| !sent.contains(i) && !is_empty) {
            let photo = &photos[*id];
            roots[at(photo)].put(photo.folder(), &|n| n.rest += 1);
        }
        for row in &going.rows {
            let photo = &photos[row.photo];
            if roots.is_empty() {
                break;
            }
            let is_off = row.out == Some(Out::Off);
            let node = roots[at(photo)].put(photo.folder(), &|n| {
                n.sent.push(row.photo);
                n.on += !is_off as usize;
                n.go += row.goes() as usize;
                n.asks += row.asks as usize;
            });
            let kind = match () {
                _ if row.asks => Kind::Asks,
                _ if row.out.is_some() => Kind::Out,
                _ if is_move => Kind::Leaves,
                _ => Kind::Goes,
            };
            let note = match row.out {
                Some(Out::Off) => String::new(),
                Some(Out::CopiedBefore) => "copied before".to_owned(),
                Some(Out::Same) => "already there".to_owned(),
                Some(Out::Clash) => "name taken, left out".to_owned(),
                None if row.asks => row.why.clone(),
                None if is_move => "leaves".to_owned(),
                None => String::new(),
            };
            node.leaves.push(Leaf {
                photo: Some(row.photo),
                name: photo.name.clone(),
                small: row.endings[1..].join(" "),
                note,
                kind,
                tick: Some(!is_off),
            });
        }
        roots.retain(|r| !r.sent.is_empty() || r.rest > 0);
        self.from = roots;

        self.to = going
            .places
            .iter()
            .enumerate()
            .map(|(n, place)| {
                let place = place.clone()?;
                shelves.want_below(&place);
                let mut root = Node::root(&place);
                // what gets there, to leave out what it replaces
                let arrives = |row: &crate::going::Row| row.goes().then(|| row.to.get(n).cloned().flatten()).flatten();
                let mut covered: HashSet<String> = HashSet::new();
                for row in going.rows.iter().filter(|r| !r.asks) {
                    // a new file only takes the place of one with its whole name
                    let name = if is_making { row.name() } else { row.stem.clone() };
                    covered.extend(arrives(row).map(|dir| key(&dir.join(name))));
                }
                let leaves = |id: &usize| is_move && going.rows.iter().any(|r| r.photo == *id && r.goes() && !r.asks);
                add_there(&mut root, &place, shelves, open, photos, &covered, &leaves);
                for row in &going.rows {
                    let Some(dir) = arrives(row) else { continue };
                    let photo = &photos[row.photo];
                    let node = root.put(&dir, &|node| {
                        node.go += 1;
                        node.asks += row.asks as usize;
                    });
                    let mut small = row.endings[1..].join(" ");
                    if is_making {
                        small = format!("from {}", photo.name);
                    } else if row.name() != photo.name {
                        small += if small.is_empty() { "" } else { ", " };
                        small += &format!("was {}", photo.name);
                    }
                    node.leaves.push(Leaf {
                        photo: Some(row.photo),
                        name: row.name(),
                        small,
                        note: row.why.replace("Name taken, ", ""),
                        kind: if row.asks { Kind::Asks } else { Kind::New },
                        tick: None,
                    });
                }
                note_new(&mut root, shelves);
                Ok(root)
            })
            .collect();
        for node in self.from.iter_mut().chain(self.to.iter_mut().flatten()) {
            sort(node);
        }
    }

    /// Only what will be at the places.
    pub fn show_new(&mut self, ui: &mut Ui, rect: Rect, tools: &mut Tools) {
        self.pane(ui, rect, 1, "Destination", "as it will be", false, &mut HashSet::new(), tools);
    }

    /// Shows both, or what is wrong with a place. Returns whether ticks changed.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, is_move: bool, off: &mut HashSet<usize>, tools: &mut Tools) -> bool {
        const ARROW: f32 = 28.0;
        let p = palette(ui.ctx());
        let half = (rect.width() - ARROW) / 2.15;
        let left = rect.with_max_x(rect.left() + half);
        let right = rect.with_min_x(left.right() + ARROW);
        let arrow = Rect::from_center_size(pos2(left.right() + ARROW / 2.0, rect.center().y), Vec2::splat(18.0));
        Icon::Arrow.paint(ui.painter(), arrow, p.muted);
        let about = if is_move { "photos that leave are dimmed" } else { "" };
        let changed = self.pane(ui, left, 0, "Origin", about, is_move, off, tools);
        self.pane(ui, right, 1, "Destination", "as it will be", is_move, off, tools);
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn pane(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        side: usize,
        title: &str,
        about: &str,
        is_move: bool,
        off: &mut HashSet<usize>,
        tools: &mut Tools,
    ) -> bool {
        let p = palette(ui.ctx());
        ui.painter().rect_filled(rect, 10, p.background);
        let head = rect.with_max_y(rect.top() + 38.0).shrink2(vec2(14.0, 0.0));
        let title = theme::layout_text(ui, title, bold(14.0));
        let x = head.left() + title.size().x + 9.0;
        ui.painter().galley(head.left_center() - vec2(0.0, title.size().y / 2.0), title, p.text);
        let about = theme::fit_text(ui.painter(), about, regular(12.5), p.muted, (head.right() - 90.0 - x).max(0.0));
        ui.painter().galley(pos2(x, head.center().y - about.size().y / 2.0), about, p.muted);

        let mut lines: Vec<Line> = Vec::new();
        let mut errors: Vec<&str> = Vec::new();
        let mut ids: Vec<(String, bool)> = Vec::new();
        let roots: Vec<(String, &Node)> = if side == 0 {
            self.from.iter().map(|n| ("from".to_owned(), n)).collect()
        } else {
            errors = self.to.iter().filter_map(|r| r.as_ref().err()).map(String::as_str).collect();
            self.to.iter().enumerate().filter_map(|(i, r)| Some((format!("to{i}"), r.as_ref().ok()?))).collect()
        };
        for (name, root) in &roots {
            self.lines(root, 0, name, &mut lines, &mut ids);
        }
        let is_any_closed = ids.iter().any(|(_, open)| !open);
        let mut flips: Vec<(String, bool)> = Vec::new();
        if !ids.is_empty() {
            let text = if is_any_closed { "Expand all" } else { "Collapse all" };
            let text = theme::layout_text(ui, text, regular(12.5));
            let area = Rect::from_center_size(head.right_center() - vec2(text.size().x / 2.0, 0.0), text.size());
            let hit = ui.interact(area.expand(5.0), ui.scope_id().with(("all", side)), Sense::click());
            let color = if hit.hovered() { p.text } else { p.muted };
            ui.painter().galley(area.min, text, color);
            if hit.clicked() {
                flips = ids.iter().map(|(id, _)| (id.clone(), is_any_closed)).collect();
            }
        }
        let list = rect.with_min_y(head.bottom());
        if lines.is_empty() {
            let text = if errors.is_empty() { "No photos left here" } else { errors[0] };
            let at = list.center_top() + vec2(0.0, 30.0);
            ui.painter().text(at, Align2::CENTER_CENTER, text, regular(14.0), p.muted);
            return false;
        }

        let mut clicked = None;
        let mut changed = false;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink2(vec2(6.0, 4.0))));
        child.spacing_mut().item_spacing.y = 0.0;
        let mut area = ScrollArea::vertical().id_salt(("tree", side)).auto_shrink(false);
        if std::mem::take(&mut self.scrolls[side])
            && let Some(cur) = self.cur
            && let Some(row) = lines.iter().position(|l| matches!(l, Line::Photo(_, leaf) if leaf.photo == Some(cur)))
        {
            let most = (lines.len() as f32 * ROW - list.height()).max(0.0);
            area = area.vertical_scroll_offset((row as f32 * ROW - list.height() / 2.0).clamp(0.0, most));
        }
        let width = list.width() - 18.0;
        area.show_rows(&mut child, ROW, lines.len(), |ui, range| {
            for i in range {
                let (row, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                match &lines[i] {
                    Line::Folder(deep, node, open) => {
                        let id = format!("{}{}", side_of(&roots, node, side), node.key);
                        let (flip, tick) = folder_row(ui, row, *deep, node, *open, side == 0, is_move, tools);
                        if flip {
                            flips.push((id, !open));
                        }
                        if tick {
                            if node.on == node.sent.len() {
                                off.extend(&node.sent);
                            } else {
                                node.sent.iter().for_each(|i| _ = off.remove(i));
                            }
                            changed = true;
                        }
                    }
                    Line::Group(deep, id, n, open) => {
                        let hit = ui.interact(row, ui.scope_id().with(id), Sense::click());
                        if hit.hovered() {
                            ui.painter().rect_filled(row, 7, p.surface);
                        }
                        let x = row.left() + *deep as f32 * INDENT;
                        twist(ui, pos2(x + 12.0, row.center().y), *open);
                        let text = format!("{} already there", count(*n, "photo"));
                        let color = p.muted.gamma_multiply(0.75);
                        let at = pos2(x + 28.0, row.center().y);
                        ui.painter().text(at, Align2::LEFT_CENTER, text, regular(12.5), color);
                        if hit.clicked() {
                            flips.push((id.clone(), !open));
                        }
                    }
                    Line::Photo(deep, leaf) => {
                        let is_cur = leaf.photo.is_some() && leaf.photo == self.cur;
                        let (hit, tick) = photo_row(ui, row, i, *deep, leaf, is_cur, tools);
                        if hit {
                            clicked = leaf.photo;
                        }
                        if let Some(photo) = leaf.photo.filter(|_| tick) {
                            if !off.remove(&photo) {
                                off.insert(photo);
                            }
                            changed = true;
                        }
                    }
                }
            }
        });
        self.open.extend(flips);
        if let Some(photo) = clicked {
            self.cur = if self.cur == Some(photo) { None } else { Some(photo) };
            if self.cur.is_some() {
                self.scrolls[1 - side] = true;
                let Trees { open, from, to, .. } = self;
                from.iter().for_each(|root| _ = root.reveal(photo, "from", open));
                for (i, root) in to.iter().enumerate() {
                    if let Ok(root) = root {
                        root.reveal(photo, &format!("to{i}"), open);
                    }
                }
            }
        }
        changed
    }

    fn lines<'a>(
        &self,
        node: &'a Node,
        deep: usize,
        side: &str,
        lines: &mut Vec<Line<'a>>,
        ids: &mut Vec<(String, bool)>,
    ) {
        let id = format!("{side}{}", node.key);
        let usual = deep == 0 || node.asks > 0 || (!node.kids.is_empty() && node.go > 0);
        let open = self.open.get(&id).copied().unwrap_or(usual);
        if !node.kids.is_empty() || !node.leaves.is_empty() {
            ids.push((id.clone(), open));
        }
        lines.push(Line::Folder(deep, node, open));
        if !open {
            return;
        }
        for kid in node.kids.values() {
            self.lines(kid, deep + 1, side, lines, ids);
        }
        let there = |leaf: &&Leaf| leaf.kind == Kind::There;
        let old = node.leaves.iter().filter(there).count();
        let is_tight = old > FEW;
        lines.extend(node.leaves.iter().filter(|l| !is_tight || !there(l)).map(|l| Line::Photo(deep + 1, l)));
        if is_tight {
            let id = id + "#";
            let open = self.open.get(&id).copied().unwrap_or(node.go == 0 && node.kids.is_empty());
            ids.push((id.clone(), open));
            lines.push(Line::Group(deep + 1, id, old, open));
            if open {
                lines.extend(node.leaves.iter().filter(there).map(|l| Line::Photo(deep + 2, l)));
            }
        }
    }
}

/// The name of the tree a folder is in.
fn side_of<'a>(roots: &'a [(String, &Node)], node: &Node, side: usize) -> &'a str {
    if side == 0 {
        return "from";
    }
    // with several places, one may be inside another: the longest fits
    let fits = roots.iter().filter(|(_, root)| holds(root, node));
    fits.map(|(name, _)| name.as_str()).next().unwrap_or("to0")
}

fn holds(root: &Node, node: &Node) -> bool {
    std::ptr::eq(root, node) || root.kids.values().any(|kid| node.path.starts_with(&kid.path) && holds(kid, node))
}

/// Adds the photos that are at a place now.
fn add_there(
    root: &mut Node,
    dir: &Path,
    shelves: &Shelves,
    open: &HashMap<String, usize>,
    photos: &[Photo],
    covered: &HashSet<String>,
    leaves: &dyn Fn(&usize) -> bool,
) {
    let Some(shelf) = shelves.known(dir).cloned() else { return };
    let mut found: BTreeMap<String, Leaf> = BTreeMap::new();
    for (lower, file) in &shelf.files {
        let is_marks = lower.ends_with(".xmp");
        if is_marks || !photo::is_photo_or_marks(Path::new(&file.name)) {
            continue;
        }
        let stem = names::stem(lower).to_owned();
        let id = open.get(&key(&dir.join(&file.name))).copied();
        if covered.contains(&key(&dir.join(&stem))) || covered.contains(&key(&dir.join(&file.name))) || id.is_some_and(|id| leaves(&id)) {
            continue;
        }
        let ending = &file.name[stem.len().min(file.name.len())..];
        match found.get_mut(&stem) {
            Some(leaf) if id.is_some() && leaf.photo.is_none() => {
                leaf.small = leaf.name[stem.len().min(leaf.name.len())..].to_owned();
                (leaf.name, leaf.photo) = (file.name.clone(), id);
            }
            Some(leaf) => leaf.small = format!("{} {ending}", leaf.small).trim().to_owned(),
            None => {
                let note = "already there".to_owned();
                let leaf = Leaf {
                    photo: id.filter(|i| *i < photos.len()),
                    name: file.name.clone(),
                    small: String::new(),
                    note,
                    kind: Kind::There,
                    tick: None,
                };
                found.insert(stem, leaf);
            }
        }
    }
    let n = found.len();
    root.put(dir, &|node| node.old += n).leaves.extend(found.into_values());
    for folder in &shelf.folders {
        let path = dir.join(folder);
        root.put(&path, &|_| {});
        add_there(root, &path, shelves, open, photos, covered, leaves);
    }
}

fn note_new(node: &mut Node, shelves: &Shelves) {
    let is_there = shelves.known(&node.path).is_none_or(|s| s.exists);
    node.is_new = node.go > 0 && node.old == 0 && !is_there;
    node.kids.values_mut().for_each(|kid| note_new(kid, shelves));
}

fn sort(node: &mut Node) {
    node.leaves.sort_by_key(|l| (l.kind != Kind::Asks, l.name.to_lowercase()));
    node.kids.values_mut().for_each(sort);
}

fn twist(ui: &Ui, at: egui::Pos2, is_open: bool) {
    let icon = if is_open { Icon::Down } else { Icon::Right };
    icon.paint(ui.painter(), Rect::from_center_size(at, Vec2::splat(13.0)), palette(ui.ctx()).muted);
}

/// Returns whether it was clicked, and whether its tick was.
#[allow(clippy::too_many_arguments)]
fn folder_row(
    ui: &mut Ui,
    row: Rect,
    deep: usize,
    node: &Node,
    is_open: bool,
    is_from: bool,
    is_move: bool,
    tools: &Tools,
) -> (bool, bool) {
    let p = palette(ui.ctx());
    let id = ui.scope_id().with((&node.key, deep, is_from));
    let hit = ui.interact(row, id, Sense::click());
    let has_more = !node.kids.is_empty() || !node.leaves.is_empty();
    if hit.hovered() && has_more {
        ui.painter().rect_filled(row, 7, p.surface);
    }
    let mid = row.center().y;
    let mut x = row.left() + deep as f32 * INDENT + 12.0;
    if has_more {
        twist(ui, pos2(x, mid), is_open);
    }
    x += 14.0;
    let mut tick = false;
    if is_from {
        let at = pos2(x + 9.0, mid);
        let all = node.sent.len();
        let state = match node.on {
            0 => Some(false),
            n if n == all => Some(true),
            _ => None,
        };
        if all == 0 {
            let dim = Rect::from_center_size(at, Vec2::splat(15.0));
            ui.painter().rect_stroke(dim, 4, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        } else {
            theme::paint_tick(ui.painter(), at, state);
            let hit = ui.interact(Rect::from_center_size(at, Vec2::splat(24.0)), id.with("tick"), Sense::click());
            hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, node.on > 0, &node.name));
            theme::focus_ring(ui, &hit, Rect::from_center_size(at, Vec2::splat(18.0)), 4);
            tick = hit.on_hover_text(if node.on == all { "Leave these out" } else { "Take all of these in" }).clicked();
        }
        x += 25.0;
    }
    let is_idle = node.go == 0;
    let fade = |c: Color32| if is_idle && !(is_from && node.on > 0) { c.gamma_multiply(0.55) } else { c };
    let icon = Rect::from_center_size(pos2(x + 9.0, mid), Vec2::splat(18.0));
    Icon::Folder.paint(ui.painter(), icon, if is_idle { fade(p.muted) } else { p.pick });
    x += 26.0;
    if let Some(place) = node.place.filter(|_| tools.places.len() > 1).and_then(|i| tools.places.get(i)) {
        let badge = Rect::from_min_size(pos2(x, mid - 8.0), vec2(18.0, 16.0));
        crate::home::paint_badge(ui.painter(), badge, &place.badge, place.color());
        x += 24.0;
    }

    // the count at the right, new ones in color
    let mut parts: Vec<(String, egui::FontId, Color32)> = Vec::new();
    let all = node.sent.len();
    let plain = |text: String| (text, regular(12.5), fade(p.muted));
    if is_from {
        parts.push(plain(match () {
            _ if all == 0 => format!("{}, not sent", count(node.rest, "photo")),
            _ if is_move && node.go > 0 => format!("{} of {all} leave", node.go),
            _ if node.on < all => format!("{} of {}", node.on, count(all, "photo")),
            _ => count(all, "photo"),
        }));
    } else {
        if node.go > 0 {
            parts.push((format!("{} new", node.go), bold(12.5), p.accent));
        }
        match (node.old, node.go) {
            (0, 0) => parts.push(plain("Empty".to_owned())),
            (0, _) => {}
            (old, 0) => parts.push(plain(format!("{old} already there"))),
            (old, _) => parts.push(plain(format!(", {old} already there"))),
        }
    }
    let mut right = row.right() - 8.0;
    for (text, font, color) in parts.into_iter().rev() {
        right -= ui.painter().text(pos2(right, mid), Align2::RIGHT_CENTER, text, font, color).width();
    }
    let tag = if node.is_new { 76.0 } else { 0.0 };
    let name = theme::fit_text(ui.painter(), &node.name, bold(14.0), fade(p.text), (right - x - 10.0 - tag).max(20.0));
    let end = x + name.size().x + 8.0;
    ui.painter().galley(pos2(x, mid - name.size().y / 2.0), name, p.text);
    if node.is_new {
        let text = theme::layout_text(ui, "new folder", regular(11.5));
        let rect = Rect::from_min_size(pos2(end, mid - 8.5), vec2(text.size().x + 10.0, 17.0));
        ui.painter().rect_stroke(rect, 5, Stroke::new(1.0, p.accent.gamma_multiply(0.7)), egui::StrokeKind::Inside);
        ui.painter().galley(rect.center() - text.size() / 2.0, text, p.accent);
    }
    theme::focus_ring(ui, &hit, row, 7);
    hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_open, &node.name));
    let flip = hit.clicked() && has_more && !tick;
    hit.on_hover_text(node.path.display().to_string());
    (flip, tick)
}

/// Returns whether it was clicked, and whether its tick was.
fn photo_row(
    ui: &mut Ui,
    row: Rect,
    i: usize,
    deep: usize,
    leaf: &Leaf,
    is_cur: bool,
    tools: &mut Tools,
) -> (bool, bool) {
    let p = palette(ui.ctx());
    let id = ui.scope_id().with(("leaf", i));
    let hit = ui.interact(row, id, if leaf.photo.is_some() { Sense::click() } else { Sense::hover() });
    let orange = theme::LAMP;
    let fill = match leaf.kind {
        Kind::New => Some(p.accent.gamma_multiply(0.14)),
        Kind::Asks if leaf.tick.is_none() => Some(orange.gamma_multiply(0.22)),
        _ if hit.hovered() => Some(p.surface),
        _ => None,
    };
    let inner = row.shrink2(vec2(0.0, 0.5));
    if let Some(fill) = fill {
        ui.painter().rect_filled(inner, 6, fill);
    }
    if is_cur {
        ui.painter().rect_stroke(inner, 6, Stroke::new(1.5, p.pick), egui::StrokeKind::Inside);
    }
    let mid = row.center().y;
    let mut x = row.left() + deep as f32 * INDENT + 6.0;
    let mut tick = false;
    if let Some(on) = leaf.tick {
        let at = pos2(x + 9.0, mid);
        theme::paint_tick(ui.painter(), at, Some(on));
        let hit = ui.interact(Rect::from_center_size(at, Vec2::splat(24.0)), id.with("tick"), Sense::click());
        hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &leaf.name));
        theme::focus_ring(ui, &hit, Rect::from_center_size(at, Vec2::splat(18.0)), 4);
        tick = hit.on_hover_text(if on { "Leave this one out" } else { "Take this one in again" }).clicked();
        x += 24.0;
    }
    let thumb = Rect::from_center_size(pos2(x + 21.0, mid), vec2(42.0, 28.0));
    match leaf.photo {
        Some(photo) => {
            let about = &tools.photos[photo];
            tools.loader.want(photo, about, Size::Small, 2);
            cards::paint_cover(ui.painter(), tools.loader, photo, about, thumb, 3.into());
            if leaf.kind != Kind::There {
                badge_on(ui, tools.places, about, thumb);
            }
            if matches!(leaf.kind, Kind::Leaves | Kind::Out) {
                ui.painter().rect_filled(thumb, 3, p.background.gamma_multiply(0.5));
            }
        }
        None => Icon::Photo.paint(ui.painter(), Rect::from_center_size(thumb.center(), Vec2::splat(17.0)), p.muted),
    }
    x += 50.0;
    let color = match leaf.kind {
        Kind::Asks => orange,
        Kind::Out | Kind::Leaves => p.muted.gamma_multiply(0.75),
        Kind::There => p.muted,
        _ => p.text,
    };
    let room = row.right() - 8.0 - x;
    let note = theme::fit_text(ui.painter(), &leaf.note, regular(12.5), if leaf.kind == Kind::Asks { orange } else { p.muted }, room * 0.6);
    let end = row.right() - 8.0 - note.size().x;
    let is_cut = note.elided;
    ui.painter().galley(pos2(end, mid - note.size().y / 2.0), note, p.muted);
    let font = if leaf.kind == Kind::Asks { bold(13.0) } else { regular(13.0) };
    let name = theme::fit_text(ui.painter(), &leaf.name, font, color, (end - x - 8.0).max(20.0));
    let after = x + name.size().x + 7.0;
    ui.painter().galley(pos2(x, mid - name.size().y / 2.0), name, color);
    if !leaf.small.is_empty() && end - after > 24.0 {
        let small = theme::fit_text(ui.painter(), &leaf.small, regular(11.5), p.muted, end - after - 8.0);
        ui.painter().galley(pos2(after, mid - small.size().y / 2.0), small, p.muted);
    }
    theme::focus_ring(ui, &hit, inner, 6);
    let clicked = hit.clicked() && !tick;
    if is_cut {
        hit.on_hover_text(&leaf.note);
    }
    (clicked, tick)
}

/// Used by the layout of the page.
pub fn top_down() -> Layout {
    Layout::top_down(Align::Min)
}
