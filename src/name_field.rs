//! A text field that also holds tokens. A token is one unit in it: click it
//! for its settings, drag it to another place.

use std::time::Duration;

use egui::{
    Align2, Color32, CursorIcon, Event, EventFilter, Id, ImeEvent, Key, LayerId, Order, Pos2, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::system;
use crate::icons::Icon;
use crate::names::{self, Chip, Piece, Token};
use crate::theme::{self, bold, palette, regular};

const LINE: f32 = 27.0;
const CHIP: f32 = 23.0;
const PADDING: Vec2 = vec2(9.0, 5.0);
/// Room for the button that clears the field.
const RIGHT: f32 = 36.0;
const HIGHEST: f32 = 104.0;
/// Room for the cross on a token.
const CROSS: f32 = 22.0;
/// Room between two tokens, where a click puts the caret.
const GAP: f32 = 7.0;

#[derive(Clone, Debug)]
enum Item {
    Char(char),
    Chip(Chip),
}

struct Drag {
    chip: Chip,
    /// Where in the field it comes from, if it does.
    from: Option<usize>,
}

#[derive(Default)]
pub struct NameField {
    items: Vec<Item>,
    /// Places between the items. The part between the two is selected.
    caret: usize,
    anchor: usize,
    last_id: u32,
    /// The token whose settings are open.
    open: Option<u32>,
    drag: Option<Drag>,
    /// Text that an input method is still composing.
    composing: String,
    typed_at: f64,
    /// Whether a \\ makes a folder. Then a typed / becomes one.
    pub has_paths: bool,
    /// Tokens that no photo has a value for.
    pub dead: Vec<Token>,
    /// Where the token with the open settings is on the screen.
    pub open_at: Option<Rect>,
    /// Whether Enter was pressed in the last frame.
    pub is_entered: bool,
    wants_focus: bool,
    /// The ending of the file, shown after the name. It can't be changed.
    pub ending: String,
    /// Whether it only shows the name, without anything to click.
    is_fixed: bool,
}

impl NameField {
    pub fn pieces(&self) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = Vec::new();
        for item in &self.items {
            match (item, pieces.last_mut()) {
                (Item::Chip(chip), _) => pieces.push(Piece::Token(chip.clone())),
                (Item::Char(c), Some(Piece::Text(text))) => text.push(*c),
                (Item::Char(c), _) => pieces.push(Piece::Text(c.to_string())),
            }
        }
        pieces
    }

    pub fn set(&mut self, pieces: &[Piece]) {
        self.items.clear();
        for piece in pieces {
            match piece {
                Piece::Text(text) => self.items.extend(text.chars().map(Item::Char)),
                Piece::Token(chip) => {
                    let item = self.new_chip(chip.clone());
                    self.items.push(item);
                }
            }
        }
        self.open = None;
        self.to(self.items.len());
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Puts a token where the caret is.
    pub fn add(&mut self, chip: Chip) {
        let item = self.new_chip(chip);
        self.insert([item]);
    }

    /// Puts text where the caret is.
    pub fn add_text(&mut self, text: &str) {
        self.insert_text(text);
    }

    pub fn add_at_end(&mut self, text: &str, chip: Chip) {
        self.to(self.items.len());
        self.insert(text.chars().map(Item::Char));
        self.add(chip);
    }

    /// Starts to drag a token from outside the field.
    pub fn drag_in(&mut self, chip: Chip) {
        self.drag = Some(Drag { chip, from: None });
    }

    /// The token whose settings are open.
    pub fn open_chip(&mut self) -> Option<&mut Chip> {
        let open = self.open?;
        self.items.iter_mut().find_map(|item| match item {
            Item::Chip(chip) if chip.id == open => Some(chip),
            _ => None,
        })
    }

    pub fn close_chip(&mut self) {
        self.open = None;
    }

    /// Takes the keyboard, with the caret at the end.
    pub fn focus(&mut self) {
        self.to(self.items.len());
        self.wants_focus = true;
    }

    fn last_id_of_field(&self) -> Id {
        Id::unique(("name field", self.has_paths))
    }

    /// Only shows these, in the given width. Returns the height.
    pub fn show_fixed(ui: &Ui, pieces: &[Piece], ending: &str, dead: &[Token], at: Pos2, width: f32) -> f32 {
        let mut field = NameField { is_fixed: true, dead: dead.to_vec(), ending: ending.to_owned(), ..NameField::default() };
        field.set(pieces);
        let places: Vec<Rect> = field.lay_out(ui, width).iter().map(|r| r.translate(at.to_vec2())).collect();
        field.paint(ui, &places, "Click to choose", Id::NULL);
        places.last().map_or(LINE, |r| r.bottom() - at.y)
    }

    fn new_chip(&mut self, chip: Chip) -> Item {
        self.last_id += 1;
        Item::Chip(Chip { id: self.last_id, ..chip })
    }

    fn to(&mut self, place: usize) {
        (self.caret, self.anchor) = (place, place);
    }

    fn selected(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// Replaces what is selected.
    fn insert(&mut self, items: impl IntoIterator<Item = Item>) {
        let selected = self.selected();
        let before = self.items.len() - selected.len();
        let end = selected.start;
        self.items.splice(selected, items);
        self.to(end + self.items.len() - before);
    }

    fn insert_text(&mut self, text: &str) {
        let divider = |c: char| if c == '/' && self.has_paths { '\\' } else { c };
        let clean = text.chars().filter(|c| !c.is_control()).map(divider);
        self.insert(clean.map(Item::Char).collect::<Vec<_>>());
    }

    fn delete(&mut self, back: bool) {
        if self.caret == self.anchor {
            self.anchor = if back { self.caret.saturating_sub(1) } else { (self.caret + 1).min(self.items.len()) };
        }
        self.insert([]);
    }

    fn selected_text(&self) -> String {
        let text = |item: &Item| match item {
            Item::Char(c) => Some(*c),
            Item::Chip(_) => None,
        };
        self.items[self.selected()].iter().filter_map(text).collect()
    }

    /// Shows the field over the whole width. Returns whether it was changed.
    pub fn show(&mut self, ui: &mut Ui, name: &str, hint: &str) -> bool {
        let p = palette(ui.ctx());
        let width = ui.available_width();
        let places = self.lay_out(ui, width - PADDING.x - RIGHT);
        let height = places.last().map_or(0.0, |r| r.top()) + LINE + 2.0 * PADDING.y;
        let (frame, _) = ui.allocate_exact_size(vec2(width, height.min(HIGHEST)), Sense::hover());
        let id = self.last_id_of_field();
        let has_focus = ui.memory(|m| m.has_focus(id));
        // a window that just opens doesn't take it at once
        if self.wants_focus {
            self.wants_focus = !has_focus;
            ui.memory_mut(|m| m.request_focus(id));
        }
        ui.painter().rect(frame, 10, p.background, Stroke::new(1.0, p.line), StrokeKind::Inside);
        if has_focus {
            ui.painter().rect_stroke(frame.expand(1.0), 10, Stroke::new(2.0, p.accent), StrokeKind::Outside);
        }

        let inside = frame.shrink2(vec2(0.0, 1.0));
        let mut changed = false;
        self.is_entered = has_focus && ui.input(|i| i.key_pressed(Key::Enter));
        self.open_at = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside));
        ScrollArea::vertical().id_salt("name").auto_shrink(false).show(&mut child, |ui| {
            let (area, _) = ui.allocate_exact_size(vec2(width - 2.0, height - 2.0), Sense::hover());
            let origin = (area.min + PADDING - vec2(0.0, 1.0)).to_vec2();
            let places: Vec<Rect> = places.iter().map(|r| r.translate(origin)).collect();
            changed = self.react(ui, area, &places, id, name);
            let is_open = |item: &Item| matches!(item, Item::Chip(chip) if Some(chip.id) == self.open);
            self.open_at = self.items.iter().position(is_open).and_then(|i| places.get(i)).copied();
            // drawn as it was laid out, and with changes in the next frame
            if changed {
                ui.ctx().request_discard("the name was edited");
            } else {
                self.paint(ui, &places, hint, id);
            }
        });
        changed
    }

    /// Where the items go, and last the place after them.
    fn lay_out(&self, ui: &Ui, width: f32) -> Vec<Rect> {
        let mut at = Pos2::ZERO;
        let mut places = Vec::with_capacity(self.items.len() + 1);
        for item in &self.items {
            let size = match item {
                Item::Char(c) => ui.ctx().fonts_mut(|f| f.glyph_width(&regular(14.0), *c)),
                Item::Chip(chip) => theme::layout_text(ui, chip.label(), bold(12.5)).size().x + 8.0 + self.cross() + GAP,
            };
            if at.x + size > width && at.x > 0.0 {
                at = pos2(0.0, at.y + LINE);
            }
            places.push(Rect::from_min_size(at, vec2(size, LINE)));
            at.x += size;
        }
        if at.x > width {
            at = pos2(0.0, at.y + LINE);
        }
        // the ending never stands alone at the start of a line
        let ending = theme::layout_text(ui, self.ending.as_str(), regular(14.0)).size().x;
        if at.x + ending > width && self.items.len() > 1 && at.x > 0.0 {
            let last = self.items.len() - 1;
            if places[last].left() > 0.0 {
                let size = places[last].size();
                places[last] = Rect::from_min_size(pos2(0.0, at.y + LINE), size);
                at = pos2(size.x, at.y + LINE);
            }
        }
        places.push(Rect::from_min_size(at, vec2(0.0, LINE)));
        places
    }

    fn cross(&self) -> f32 {
        if self.is_fixed { 8.0 } else { CROSS }
    }

    /// The place between items that is nearest to a point.
    fn place_at(places: &[Rect], point: Pos2) -> usize {
        let last = places[places.len() - 1];
        let y = point.y.clamp(places[0].top(), last.bottom() - 1.0);
        let line = |r: &Rect| r.top() <= y && y < r.bottom();
        for (i, place) in places.iter().enumerate().filter(|(_, r)| line(r)) {
            if point.x < place.center().x {
                return i;
            }
        }
        // the end of the line
        places.iter().rposition(line).map_or(places.len() - 1, |i| (i + 1).min(places.len() - 1))
    }

    fn react(&mut self, ui: &mut Ui, area: Rect, places: &[Rect], id: Id, name: &str) -> bool {
        let response = ui.interact(area, id, Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let chip_at = |field: &Self, at: Pos2| {
            let i = places.iter().position(|r| r.shrink2(vec2(GAP / 2.0 + 1.5, 2.0)).contains(at))?;
            matches!(field.items.get(i), Some(Item::Chip(_))).then_some(i)
        };
        let on_ending = |at: Pos2| {
            let end = places[places.len() - 1];
            !self.ending.is_empty() && !self.items.is_empty() && at.y >= end.top() && at.y < end.bottom() && {
                let width = theme::layout_text(ui, self.ending.as_str(), regular(14.0)).size().x;
                (end.left() + 3.0..end.left() + width).contains(&at.x)
            }
        };
        let is_on_ending = response.hover_pos().is_some_and(on_ending);
        let on_cross = |i: usize, at: Pos2| at.x > places[i].right() - GAP / 2.0 - CROSS;
        let mut changed = false;

        let origin = ui.input(|i| i.pointer.press_origin());
        // a quick click may press and let go within one frame
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if pressed && (response.is_pointer_button_down_on() || response.clicked()) {
            response.request_focus();
            if let Some(at) = pointer.filter(|at| chip_at(self, *at).is_none()) {
                let place = Self::place_at(places, at);
                self.caret = place;
                if !ui.input(|i| i.modifiers.shift) {
                    self.anchor = place;
                }
                self.typed_at = ui.input(|i| i.time);
            }
        }
        if response.drag_started()
            && let Some(i) = origin.and_then(|at| chip_at(self, at))
            && let Item::Chip(chip) = &self.items[i]
        {
            self.drag = Some(Drag { chip: chip.clone(), from: Some(i) });
        } else if response.dragged()
            && self.drag.is_none()
            && let Some(at) = pointer
        {
            self.caret = Self::place_at(places, at);
        }
        if response.double_clicked() && response.interact_pointer_pos().is_some_and(|at| chip_at(self, at).is_none()) {
            (self.anchor, self.caret) = (0, self.items.len());
        } else if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
            && let Some(i) = chip_at(self, at)
            && let Item::Chip(chip) = &self.items[i]
        {
            if on_cross(i, at) {
                self.items.remove(i);
                self.to(i);
                changed = true;
            } else {
                self.open = if self.open == Some(chip.id) { None } else { Some(chip.id) };
                self.to(i + 1);
            }
        }
        if let Some(at) = response.hover_pos() {
            let icon = match chip_at(self, at) {
                Some(i) if on_cross(i, at) => CursorIcon::PointingHand,
                Some(_) => CursorIcon::Grab,
                None if is_on_ending => CursorIcon::Default,
                None => CursorIcon::Text,
            };
            ui.ctx().set_cursor_icon(icon);
            if is_on_ending {
                response.clone().on_hover_text_at_pointer("The file type. It stays as it is.");
            }
            if let Some(Item::Chip(chip)) = chip_at(self, at).map(|i| &self.items[i])
                && self.dead.contains(&chip.token)
            {
                let why = names::about_dead(&[chip.token]);
                response.clone().on_hover_text_at_pointer(why);
            }
        }

        changed |= self.drop_chip(ui, area, places, pointer);
        if response.has_focus() {
            ui.memory_mut(|m| {
                let filter = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
                m.set_focus_lock_filter(id, filter);
            });
            changed |= self.keyboard(ui);
            let caret = places[self.caret.min(places.len() - 1)];
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: area,
                    cursor_rect: caret.with_max_x(caret.left() + 1.0),
                    should_interrupt_composition: false,
                });
            });
        }
        changed
    }

    /// Follows a token that is dragged.
    fn drop_chip(&mut self, ui: &Ui, area: Rect, places: &[Rect], pointer: Option<Pos2>) -> bool {
        let Some(drag) = &self.drag else { return false };
        let place = pointer.filter(|at| area.expand2(vec2(10.0, 8.0)).contains(*at)).map(|at| {
            self.caret = Self::place_at(places, at);
            self.anchor = self.caret;
            self.caret
        });
        self.typed_at = ui.input(|i| i.time); // the caret shows where it goes
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if ui.input(|i| i.pointer.any_down()) {
            if let Some(at) = pointer {
                let p = palette(ui.ctx());
                let painter = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged token")));
                let text = painter.layout_no_wrap(drag.chip.label(), bold(12.5), p.text);
                let rect = Rect::from_min_size(at + vec2(10.0, 8.0), vec2(text.size().x + 18.0, CHIP));
                painter.rect(rect, 7, p.line, Stroke::new(1.0, p.muted), StrokeKind::Inside);
                painter.galley(rect.center() - text.size() / 2.0, text, p.text);
            }
            return false;
        }
        let Some(Drag { chip, from }) = self.drag.take() else { return false };
        let Some(place) = place else { return false };
        match from {
            Some(from) => {
                let item = self.items.remove(from);
                let place = if place > from { place - 1 } else { place };
                self.items.insert(place, item);
                self.to(place + 1);
                place != from
            }
            None => {
                self.add(chip);
                true
            }
        }
    }

    fn keyboard(&mut self, ui: &Ui) -> bool {
        let mut changed = false;
        let time = ui.input(|i| i.time);
        for event in ui.input(|i| i.events.clone()) {
            let before = changed;
            match event {
                Event::Text(text) | Event::Paste(text) | Event::Ime(ImeEvent::Commit(text)) => {
                    self.composing.clear();
                    changed |= !text.is_empty();
                    self.insert_text(&text);
                }
                Event::Ime(ImeEvent::Preedit { text, .. }) => self.composing = text,
                Event::Copy => ui.ctx().copy_text(self.selected_text()),
                Event::Cut if self.caret != self.anchor => {
                    ui.ctx().copy_text(self.selected_text());
                    self.insert([]);
                    changed = true;
                }
                Event::Key { key, pressed: true, modifiers, .. } if self.composing.is_empty() => {
                    let selected = self.selected();
                    let is_plain = !modifiers.shift && !selected.is_empty();
                    let to = match key {
                        Key::Backspace | Key::Delete => {
                            changed |= !selected.is_empty()
                                || if key == Key::Backspace { self.caret > 0 } else { self.caret < self.items.len() };
                            self.delete(key == Key::Backspace);
                            None
                        }
                        Key::A if modifiers.command => {
                            (self.anchor, self.caret) = (0, self.items.len());
                            None
                        }
                        Key::ArrowLeft if is_plain => Some(selected.start),
                        Key::ArrowRight if is_plain => Some(selected.end),
                        Key::ArrowLeft => Some(self.caret.saturating_sub(1)),
                        Key::ArrowRight => Some((self.caret + 1).min(self.items.len())),
                        Key::Home | Key::ArrowUp => Some(0),
                        Key::End | Key::ArrowDown => Some(self.items.len()),
                        _ => continue,
                    };
                    if let Some(to) = to {
                        self.caret = to;
                        if !modifiers.shift {
                            self.anchor = to;
                        }
                    }
                    self.typed_at = time;
                }
                _ => {}
            }
            if changed != before {
                self.typed_at = time;
            }
        }
        changed
    }

    fn paint(&self, ui: &Ui, places: &[Rect], hint: &str, id: Id) {
        let p = palette(ui.ctx());
        let paint = ui.painter();
        let has_focus = ui.memory(|m| m.has_focus(id));
        let selected = self.selected();
        if self.items.is_empty() && self.composing.is_empty() {
            paint.text(places[0].left_center(), Align2::LEFT_CENTER, hint, regular(14.0), p.muted);
        } else if !self.ending.is_empty() {
            let composed = paint.layout_no_wrap(self.composing.clone(), regular(14.0), p.muted).size().x;
            let is_at_end = self.caret == self.items.len();
            let at = places[places.len() - 1].left_center() + vec2(if is_at_end { composed } else { 0.0 }, 0.0);
            paint.text(at, Align2::LEFT_CENTER, &self.ending, regular(14.0), p.muted);
        }
        for (i, (item, place)) in self.items.iter().zip(places).enumerate() {
            if has_focus && selected.contains(&i) {
                paint.rect_filled(*place, 0, p.accent.gamma_multiply(0.35));
            }
            match item {
                Item::Char(c) => _ = paint.text(place.left_center(), Align2::LEFT_CENTER, system::shown(&c.to_string()), regular(14.0), p.text),
                Item::Chip(chip) => {
                    let is_open = self.open == Some(chip.id);
                    let (fill, color) = match () {
                        _ if self.dead.contains(&chip.token) => (p.reject.gamma_multiply(0.45), p.text),
                        _ if is_open => (p.accent, p.background),
                        _ => (p.line, p.text),
                    };
                    let is_dragged = self.drag.as_ref().is_some_and(|d| d.from == Some(i));
                    let fade = |c: Color32| if is_dragged { c.gamma_multiply(0.4) } else { c };
                    let rect = Rect::from_center_size(place.center(), vec2(place.width() - GAP, CHIP));
                    paint.rect_filled(rect, 7, fade(fill));
                    let at = rect.left_center() + vec2(8.0, 0.0);
                    paint.text(at, Align2::LEFT_CENTER, chip.label(), bold(12.5), fade(color));
                    if self.is_fixed {
                        continue;
                    }
                    let cross = Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), Vec2::splat(11.0));
                    Icon::Cross.paint(paint, cross, fade(color).gamma_multiply(0.7));
                }
            }
        }
        if self.is_fixed || (!has_focus && self.drag.is_none()) {
            return;
        }
        let mut caret = places[self.caret.min(places.len() - 1)];
        if !self.composing.is_empty() {
            let text = paint.layout_no_wrap(self.composing.clone(), regular(14.0), p.text);
            let rect = Rect::from_min_size(caret.min, vec2(text.size().x, LINE));
            paint.rect_filled(rect, 0, p.raised);
            paint.hline(rect.x_range(), rect.bottom() - 4.0, Stroke::new(1.0, p.text));
            paint.galley(rect.left_center() - vec2(0.0, text.size().y / 2.0), text, p.text);
            caret = caret.translate(vec2(rect.width(), 0.0));
        }
        let since = ui.input(|i| i.time) - self.typed_at;
        if since.rem_euclid(1.1) < 0.6 {
            paint.vline(caret.left(), caret.shrink(4.0).y_range(), Stroke::new(1.5, p.accent));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::Token;

    #[test]
    fn text_and_tokens_are_edited_as_one() {
        let mut field = NameField::default();
        field.set(&[Piece::Token(Chip::new(Token::Date)), Piece::Text("_x".into())]);
        let ids = |f: &NameField| -> Vec<u32> {
            f.items.iter().filter_map(|i| if let Item::Chip(c) = i { Some(c.id) } else { None }).collect()
        };
        field.delete(true);
        field.insert_text("ab\n");
        field.add(Chip::new(Token::Date));
        assert_eq!(ids(&field), [1, 2]);
        let pieces = field.pieces();
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[1], Piece::Text("_ab".into()));

        (field.anchor, field.caret) = (4, 1);
        assert_eq!(field.selected_text(), "_ab");
        field.insert_text("é");
        assert_eq!((field.pieces()[1].clone(), field.caret), (Piece::Text("é".into()), 2));
        field.to(0);
        field.delete(false);
        assert_eq!(field.items.len(), 2);
        field.delete(true); // nothing before it
        assert_eq!(field.items.len(), 2);
    }

    #[test]
    fn points_lead_to_the_nearest_place() {
        // two on the first line, one on the second
        let r = |x: f32, y: f32, w: f32| Rect::from_min_size(pos2(x, y), vec2(w, LINE));
        let places = [r(0.0, 0.0, 50.0), r(50.0, 0.0, 10.0), r(0.0, LINE, 10.0), r(10.0, LINE, 0.0)];
        let at = |x, y| NameField::place_at(&places, pos2(x, y));
        assert_eq!([at(-5.0, -9.0), at(20.0, 5.0), at(40.0, 5.0), at(300.0, 5.0)], [0, 0, 1, 2]);
        assert_eq!([at(1.0, 40.0), at(9.0, 40.0), at(300.0, 400.0)], [2, 3, 3]);
    }
}
