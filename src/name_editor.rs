//! Where names are made: the field with its tokens, the list of tokens, and
//! the kept names. Rename shows it in its panel, Copy and Move in a window.

use std::collections::{HashMap, HashSet};

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Color32, CursorIcon, Id, Key, Layout, Modifiers, Rect, Response, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextFormat, Ui, Vec2, pos2, vec2,
};

use crate::system;
use crate::icons::Icon;
use crate::more::{More, NamePreset};
use crate::name_field::NameField;
use crate::names::{self, Chip, Kind, Letters, Once, Piece, Token};
use crate::photo::Photo;
use crate::theme::{self, Btn, Look, bold, caption, palette, regular};

/// The box that asks for a name when one is kept or edited.
struct Saving {
    name: String,
    /// The one that is edited.
    of: Option<usize>,
    /// Whether to ask before replacing the one with the same name.
    asks: bool,
    has_focus: bool,
}

#[derive(Default)]
pub struct NameEditor {
    pub field: NameField,
    pub letters: Letters,
    filter: String,
    /// The settings chosen in the list, for each token.
    chosen: HashMap<Token, Chip>,
    saving: Option<Saving>,
    gone: Option<(NamePreset, usize)>,
    /// Tokens that no photo has, for `dead_for`.
    dead: HashSet<Token>,
    dead_for: Option<u64>,
    /// Whether the field leaves out the ending of the file.
    pub no_ending: bool,
}

/// The photos that get names.
pub struct About<'a> {
    pub photos: &'a [(usize, &'a Photo)],
    /// The one in the examples, and its place among them.
    pub sample: Option<(usize, &'a Photo, usize)>,
    pub once: Once,
    /// Changes when the photos do.
    pub stamp: u64,
    /// The ending of new files, if photos don't keep theirs.
    pub made: Option<&'static str>,
}

impl About<'_> {
    /// The ending the photo in the example gets, with its dot.
    pub fn ending(&self) -> String {
        if let Some(made) = self.made {
            return made.to_owned();
        }
        let of = |photo: &Photo| photo.name[names::stem(&photo.name).len()..].to_owned();
        self.sample.map(|(_, photo, _)| of(photo)).unwrap_or_default()
    }
}

impl NameEditor {
    pub fn new(has_paths: bool, pieces: &[Piece], letters: Letters) -> NameEditor {
        let mut editor = NameEditor { letters, ..NameEditor::default() };
        editor.field.has_paths = has_paths;
        editor.field.set(pieces);
        editor
    }

    /// Forgets what was only meant for one visit.
    pub fn start(&mut self) {
        self.filter.clear();
        self.saving = None;
        self.gone = None;
        self.field.close_chip();
    }

    pub fn is_same(&self, pieces: &[Piece], letters: Letters) -> bool {
        self.letters == letters && names::is_same(&self.field.pieces(), pieces)
    }

    /// The name of the preset that is edited.
    pub fn edited<'a>(&self, more: &'a More) -> Option<&'a str> {
        let at = self.saving.as_ref()?.of?;
        more.name_presets.as_ref()?.get(at).map(|p| p.name.as_str())
    }

    /// The field with the button that empties it. Returns whether it changed.
    pub fn show_field(&mut self, ui: &mut Ui, about: &About, name: &str, hint: &str, is_bad: bool) -> bool {
        let p = palette(ui.ctx());
        self.field.dead = names::dead_tokens(&self.field.pieces(), about.photos, about.once);
        self.field.ending = if self.no_ending { String::new() } else { about.ending() };
        let top = ui.cursor().min;
        let width = ui.available_width();
        let mut changed = self.field.show(ui, name, hint);
        let bottom = ui.min_rect().bottom();
        if is_bad {
            let rect = Rect::from_min_max(top, pos2(top.x + width, bottom));
            ui.painter().rect_stroke(rect, 10, Stroke::new(1.5, p.reject), StrokeKind::Inside);
        }
        let line = Rect::from_min_size(top, vec2(width, 37.0));
        if !self.field.is_empty() && theme::clear_button(ui, line, "Clear") {
            self.field.set(&[]);
            changed = true;
        }
        changed | self.chip_settings(ui, about)
    }

    /// The settings of the token that was clicked, under it.
    fn chip_settings(&mut self, ui: &mut Ui, about: &About) -> bool {
        let Some(at) = self.field.open_at else { return false };
        let field = ui.min_rect();
        let Some(chip) = self.field.open_chip() else { return false };
        let kind = chip.token.kind();
        if kind == Kind::Plain {
            return false;
        }
        let ctx = ui.ctx().clone();
        let mut changed = false;
        let area = egui::Area::new(Id::unique("token settings"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(at.left(), at.bottom() + 5.0))
            .constrain(true);
        let shown = area.show(&ctx, |ui| {
            theme::popup_frame(&ctx, 11).corner_radius(10).show(ui, |ui| {
                ui.set_max_width(290.0);
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(RichText::new(chip.token.name()).font(bold(13.0)));
                let mut number = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui) -> bool| {
                    ui.horizontal(|ui| {
                        ui.add_sized(vec2(70.0, 28.0), egui::Label::new(name));
                        changed |= add(ui);
                    });
                };
                match kind {
                    Kind::Counter => {
                        number(ui, "Digits", &mut |ui| theme::number(ui, &mut chip.digits, 1..=8, 64.0));
                        number(ui, "Start at", &mut |ui| theme::number(ui, &mut chip.start, 0..=999_999, 64.0));
                        number(ui, "Count by", &mut |ui| theme::number(ui, &mut chip.step, -999..=999, 64.0));
                    }
                    Kind::Random => {
                        number(ui, "Length", &mut |ui| theme::number(ui, &mut chip.length, 1..=32, 64.0));
                    }
                    _ => {}
                }
                let sample = about.sample.map(|(id, photo, _)| names::examples(chip, id, photo, about.once));
                if let Some((list, head)) = sample.filter(|(list, _)| !list.is_empty()) {
                    if !head.is_empty() {
                        caption(ui, head);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(5.0);
                        for (format, example) in &list {
                            if format_button(ui, example, format, chip.format == *format) {
                                chip.format = format.clone();
                                changed = true;
                            }
                        }
                    });
                }
                if matches!(kind, Kind::Dated(_)) {
                    ui.horizontal(|ui| {
                        ui.label("Own format");
                        let field = theme::text_field(ui, &mut chip.format, "yyyy-MM-dd", vec2(150.0, 28.0));
                        changed |= field.changed();
                    });
                }
            });
        });
        let outside = ctx.input(|i| {
            let pressed = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten();
            pressed.is_some_and(|at| !shown.response.rect.contains(at) && !field.contains(at))
        });
        if outside || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.field.close_chip();
        }
        changed
    }

    /// All tokens, in a box of the given height. Returns whether one was added.
    pub fn show_tokens(&mut self, ui: &mut Ui, about: &About, more: &mut More, height: f32) -> bool {
        let p = palette(ui.ctx());
        if self.dead_for != Some(about.stamp) {
            self.dead_for = Some(about.stamp);
            let chips = names::PARTS.iter().flat_map(|(_, tokens)| *tokens).map(|t| Piece::Token(Chip::new(*t)));
            self.dead = names::dead_tokens(&chips.collect::<Vec<_>>(), about.photos, about.once).into_iter().collect();
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_stroke(rect, 11, Stroke::new(1.0, p.line), StrokeKind::Inside);
        let has_paths = self.field.has_paths;
        let mut added: Option<Chip> = None;
        let mut adds_folder = false;
        theme::area(ui, rect.shrink(8.0), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            let size = vec2(ui.available_width(), theme::FIELD);
            theme::icon_field(ui, Icon::Find, &mut self.filter, "Find a token", size);
            let wanted = self.filter.trim().to_lowercase();
            let hide = theme::tiny_switch(ui, &mut more.tokens_hidden, "Hide unavailable").1;
            hide.on_hover_text("Hides tokens that have no value for any of these photos");
            ScrollArea::vertical().id_salt("tokens").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (mut any, mut hidden) = (false, false);
                for (part, tokens) in names::PARTS {
                    let fits = |name: &str| format!("{name} {part}").to_lowercase().contains(&wanted);
                    let mut shown: Vec<Token> = Vec::new();
                    for token in tokens.iter().filter(|t| has_paths || !t.is_for_paths()).filter(|t| fits(t.name())) {
                        if more.tokens_hidden && self.dead.contains(token) {
                            hidden = true;
                        } else if *token != Token::Subfolder || "subfolder folders \\".contains(&wanted) {
                            shown.push(*token);
                        }
                    }
                    if shown.is_empty() {
                        continue;
                    }
                    if std::mem::replace(&mut any, true) {
                        ui.add_space(6.0);
                        theme::separator(ui);
                        ui.add_space(4.0);
                    }
                    let folded = wanted.is_empty() && more.tokens_folded.iter().any(|f| f == part);
                    if section_title(ui, part, folded) && wanted.is_empty() {
                        if folded {
                            more.tokens_folded.retain(|f| f != part);
                        } else {
                            more.tokens_folded.push(part.to_owned());
                        }
                    }
                    if folded {
                        continue;
                    }
                    for token in shown {
                        let chip = self.chosen.get(&token).cloned().unwrap_or_else(|| Chip::new(token));
                        let is_dead = self.dead.contains(&token);
                        let value = match (token, about.sample) {
                            (Token::Subfolder, _) => system::shown("\\"),
                            (_, Some((id, photo, _))) => chip.value(id, photo, 0, about.once),
                            _ => String::new(),
                        };
                        let (row, format) = token_row(ui, token, &value, is_dead);
                        if let Some(button) = format.filter(|_| !is_dead) {
                            if let Some(chip) = format_menu(&button, &chip, about) {
                                self.chosen.insert(token, chip);
                            }
                        }
                        if row.drag_started() && token != Token::Subfolder {
                            self.field.drag_in(chip);
                        } else if row.clicked() {
                            if token == Token::Subfolder {
                                adds_folder = true;
                            } else {
                                added = Some(chip);
                            }
                        }
                    }
                }
                if !any {
                    ui.vertical_centered(|ui| {
                        ui.add_space(20.0);
                        let text = if hidden { "No photo here has this data" } else { "No such token" };
                        ui.label(RichText::new(text).weak());
                    });
                }
            });
        });
        let changed = added.is_some() || adds_folder;
        if let Some(chip) = added {
            self.field.add(chip);
        } else if adds_folder {
            self.field.add_text("\\");
        }
        changed
    }

    pub fn show_letters(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = theme::FIELD;
            ui.label("Capitalization");
            let size = vec2(130.0, theme::FIELD);
            if let Some(letters) = theme::dropdown(ui, "letters", self.letters, &Letters::ALL, size) {
                self.letters = letters;
                changed = true;
            }
        });
        changed
    }

    /// The kept names, with buttons to edit, delete and keep them. Without
    /// folders only those that make none. Returns whether the name changed.
    pub fn show_presets(&mut self, ui: &mut Ui, about: &About, more: &mut More, height: f32) -> bool {
        let p = palette(ui.ctx());
        let presets = more.name_presets.get_or_insert_default();
        let pieces = self.field.pieces();
        let is_usable = !pieces.is_empty() && names::hollow(&pieces).is_none();
        let bottom = ui.cursor().top() + height;
        ui.spacing_mut().item_spacing.y = 6.0;
        let line = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 30.0));
        ui.allocate_rect(line, Sense::hover());
        theme::area(ui, line, theme::row_layout_right(), |ui| {
            ui.add_enabled_ui(is_usable, |ui| {
                if theme::icon_button_with(ui, Icon::Save, "Save as a preset", 28.0, self.saving.is_some(), false).clicked()
                {
                    let saving = Saving { name: String::new(), of: None, asks: false, has_focus: false };
                    self.saving = if self.saving.is_some() { None } else { Some(saving) };
                }
            });
        });
        ui.painter().text(line.left_center(), Align2::LEFT_CENTER, "Presets", bold(14.0), p.text);

        self.saving_box(ui, presets, &pieces, is_usable);

        let mut changed = false;
        let mut act = None;
        let room = bottom - ui.cursor().top() - if self.gone.is_some() { 36.0 } else { 0.0 };
        ScrollArea::vertical().id_salt("presets").max_height(room.max(60.0)).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut any = false;
            for (i, preset) in presets.iter().enumerate() {
                if !self.field.has_paths && names::has_folders(&preset.pieces) {
                    continue;
                }
                any = true;
                let is_on = preset.letters == self.letters && names::is_same(&preset.pieces, &pieces);
                if let Some(what) = preset_row(ui, i, preset, about, is_on) {
                    act = Some((i, what));
                }
            }
            if !any {
                ui.vertical_centered(|ui| ui.label(RichText::new("No presets").weak()));
            }
        });
        match act {
            Some((i, Act::Use)) | Some((i, Act::Edit)) => {
                self.field.set(&presets[i].pieces);
                self.letters = presets[i].letters;
                changed = true;
                if act.is_some_and(|(_, a)| a == Act::Edit) {
                    let name = presets[i].name.clone();
                    self.saving = Some(Saving { name, of: Some(i), asks: false, has_focus: false });
                }
            }
            Some((i, Act::Delete)) => {
                self.gone = Some((presets.remove(i), i));
                self.saving = None;
            }
            None => {}
        }
        if let Some((gone, at)) = &self.gone {
            let (name, at) = (gone.name.clone(), *at);
            if undo_line(ui, &format!("{name} was deleted"))
                && let Some((gone, _)) = self.gone.take()
            {
                presets.insert(at.min(presets.len()), gone);
            }
        }
        changed
    }

    fn saving_box(&mut self, ui: &mut Ui, presets: &mut Vec<NamePreset>, pieces: &[Piece], is_usable: bool) {
        let Some(saving) = &mut self.saving else { return };
        let p = palette(ui.ctx());
        let (mut save, mut cancel, mut replace) = (false, false, false);
        let frame = egui::Frame::new().fill(p.background).corner_radius(10).inner_margin(egui::Margin::same(9));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 24.0;
                let text = if saving.of.is_some() { "Change it, then save" } else { "Save as a preset" };
                ui.label(RichText::new(text).font(bold(13.0)));
                ui.with_layout(theme::row_layout_right(), |ui| {
                    cancel = theme::icon_button_with(ui, Icon::Cross, "Cancel", 24.0, false, false).clicked();
                });
            });
            ui.horizontal(|ui| {
                let size = vec2(ui.available_width() - 62.0, theme::FIELD);
                let field = theme::text_field(ui, &mut saving.name, "Name of the preset", size);
                if !std::mem::replace(&mut saving.has_focus, true) {
                    field.request_focus();
                }
                saving.asks &= !field.changed();
                save = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let is_ready = is_usable && !saving.name.trim().is_empty() && !saving.asks;
                ui.add_enabled_ui(is_ready, |ui| {
                    let button = Btn::new("Save").look(Look::Primary).height(theme::FIELD).padding(11.0);
                    save |= button.show(ui).clicked();
                });
                save &= is_ready;
            });
            if saving.asks {
                ui.label(format!("{} already exists.", saving.name.trim()));
                ui.horizontal(|ui| {
                    if Btn::new("Other name").small().show(ui).clicked() {
                        saving.asks = false;
                        saving.has_focus = false;
                    }
                    replace = Btn::new("Overwrite").small().look(Look::Danger).show(ui).clicked();
                });
            }
        });
        // Escape closes only this
        cancel |= ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if save || replace {
            let name = saving.name.trim().to_owned();
            let same = |(i, p): (usize, &NamePreset)| Some(i) != saving.of && p.name.to_lowercase() == name.to_lowercase();
            let other = presets.iter().enumerate().position(same);
            if other.is_some() && !replace {
                saving.asks = true;
                return;
            }
            let preset = NamePreset { name, pieces: pieces.to_vec(), letters: self.letters };
            match (saving.of, other) {
                (Some(of), Some(other)) => {
                    presets[other] = preset;
                    presets.remove(of);
                }
                (Some(at), None) | (None, Some(at)) => presets[at] = preset,
                (None, None) => presets.push(preset),
            }
            self.gone = None;
            cancel = true;
        }
        if cancel {
            self.saving = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Use,
    Edit,
    Delete,
}

/// A line that says what was deleted. Returns whether to bring it back.
pub fn undo_line(ui: &mut Ui, text: &str) -> bool {
    let mut undo = false;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 64.0).max(20.0);
        let text = theme::fit_text(ui.painter(), text, regular(13.0), palette(ui.ctx()).muted, width);
        ui.add_sized(vec2(width, 28.0), egui::Label::new(text).halign(Align::Min));
        undo = Btn::new("Undo").small().show(ui).clicked();
    });
    undo
}

fn preset_row(ui: &mut Ui, i: usize, preset: &NamePreset, about: &About, is_on: bool) -> Option<Act> {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 2.0, 46.0), Sense::click());
    let is_near = ui.rect_contains_pointer(rect);
    if is_on {
        ui.painter().rect_filled(rect, 0, p.accent.gamma_multiply(0.18));
    } else if is_near {
        ui.painter().rect_filled(rect, 0, p.raised);
    }
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, if is_on { p.accent } else { p.line }));
    let dead = names::dead_tokens(&preset.pieces, about.photos, about.once);
    let example = about.sample.map(|(id, photo, n)| {
        let target = names::target(&preset.pieces, preset.letters, id, photo, n, about.once);
        let all = target.folders.iter().map(String::as_str).chain([target.stem.as_str()]);
        system::shown(&all.collect::<Vec<_>>().join("\\"))
    });
    let (second, color) = match dead.is_empty() {
        true => (example.unwrap_or_default(), p.muted),
        false => (names::about_dead(&dead), p.error),
    };
    let width = rect.width() - if is_near { 70.0 } else { 14.0 };
    let name = theme::fit_text(ui.painter(), &preset.name, bold(13.0), p.text, width);
    let second = theme::fit_text(ui.painter(), &second, regular(12.5), color, width);
    let at = rect.min + vec2(7.0, (rect.height() - name.size().y - second.size().y) / 2.0);
    let below = at + vec2(0.0, name.size().y);
    ui.painter().galley(at, name, p.text);
    ui.painter().galley(below, second, color);
    theme::focus_ring(ui, &response, rect, 3);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_on, &preset.name));
    let mut act = response.clicked().then_some(Act::Use);
    if is_near {
        let buttons = Rect::from_min_max(pos2(rect.right() - 62.0, rect.top()), rect.max);
        theme::area(ui, buttons, theme::row_layout(), |ui| {
            ui.push_id(("preset", i), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button_with(ui, Icon::Pencil, "Edit", 28.0, false, false).clicked() {
                    act = Some(Act::Edit);
                }
                if theme::icon_button_with(ui, Icon::Bin, "Delete", 28.0, false, false).clicked() {
                    act = Some(Act::Delete);
                }
            });
        });
    }
    response.on_hover_text(names::in_words(&preset.pieces));
    act
}

/// A title that opens and closes its part.
fn section_title(ui: &mut Ui, text: &str, is_folded: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 24.0), Sense::click());
    let color = if response.hovered() { p.text } else { p.muted };
    let icon = Rect::from_center_size(rect.left_center() + vec2(9.0, 0.0), Vec2::splat(12.0));
    if is_folded { Icon::Right } else { Icon::Down }.paint(ui.painter(), icon, color);
    ui.painter().text(rect.left_center() + vec2(20.0, 0.0), Align2::LEFT_CENTER, text, bold(12.5), color);
    theme::focus_ring(ui, &response, rect, 6);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, !is_folded, text));
    response.on_hover_text(if is_folded { "Open this section" } else { "Close this section" }).clicked()
}

/// Settings that can be chosen in the list.
fn choices(chip: &Chip, about: &About) -> (Vec<(Chip, String)>, &'static str) {
    match chip.token.kind() {
        Kind::Counter => {
            let digits = |n: usize| Chip { digits: n, ..chip.clone() };
            ((1..=5).map(|n| (digits(n), format!("{:0n$}", chip.start))).collect(), "")
        }
        Kind::Random => {
            let length = |n: usize| (Chip { length: n, ..chip.clone() }, format!("{n} characters"));
            ([4, 6, 8, 12, 16].map(length).into(), "")
        }
        _ => {
            let Some((id, photo, _)) = about.sample else { return (Vec::new(), "") };
            let (list, head) = names::examples(chip, id, photo, about.once);
            let with = |(format, text)| (Chip { format, ..chip.clone() }, text);
            (list.into_iter().map(with).collect(), head)
        }
    }
}

fn format_menu(button: &Response, chip: &Chip, about: &About) -> Option<Chip> {
    if !button.clicked() && !egui::Popup::is_id_open(&button.ctx, egui::Popup::default_response_id(button)) {
        return None;
    }
    let (mut list, head) = choices(chip, about);
    let entries: Vec<(String, bool)> = list.iter().map(|(c, text)| (text.clone(), c == chip)).collect();
    theme::menu(button, head, &entries).map(|i| list.swap_remove(i).0)
}

/// Returns the row, and the button for its format if it has several.
fn token_row(ui: &mut Ui, token: Token, value: &str, is_dead: bool) -> (Response, Option<Response>) {
    let p = palette(ui.ctx());
    let width = ui.available_width() - 6.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 23.0), Sense::click_and_drag());
    let fade = if value.is_empty() { 0.5 } else { 1.0 };
    let name = theme::layout_text(ui, token.name(), bold(12.0));
    let fill = if response.hovered() || response.dragged() { p.muted.gamma_multiply(0.45) } else { p.line };
    let size = vec2(name.size().x + 14.0, 19.0);
    let has_formats = token.kind() != Kind::Plain && token != Token::Uuid;
    let chip = Rect::from_min_size(pos2(rect.left() + 5.0, rect.center().y - 9.5), size);
    let corners = if has_formats && !is_dead {
        egui::CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }
    } else {
        egui::CornerRadius::same(5)
    };
    ui.painter().rect_filled(chip, corners, fill.gamma_multiply(fade));
    ui.painter().galley(chip.center() - name.size() / 2.0, name, p.text.gamma_multiply(fade));
    let mut left = chip.right();
    let format = (has_formats && !is_dead).then(|| {
        let arrow = Rect::from_min_size(chip.right_top() + vec2(1.0, 0.0), vec2(18.0, 19.0));
        let response = ui.interact(arrow, ui.scope_id().with((token, "format")), Sense::click());
        let fill = if response.hovered() { p.muted.gamma_multiply(0.6) } else { p.line };
        let corners = egui::CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 };
        ui.painter().rect_filled(arrow, corners, fill);
        Icon::Down.paint(ui.painter(), Rect::from_center_size(arrow.center(), Vec2::splat(10.0)), p.text);
        theme::focus_ring(ui, &response, arrow, 5);
        let label = format!("Format of {}", token.name());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        left = arrow.right();
        response.on_hover_text("Choose the format")
    });
    let shown = if value.is_empty() { "empty" } else { value };
    let room = rect.right() - left - 16.0;
    let text = theme::fit_text(ui.painter(), shown, regular(12.5), p.muted.gamma_multiply(fade), room);
    let at = pos2(rect.right() - 4.0 - text.size().x, rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, p.muted);
    theme::focus_ring(ui, &response, rect, 6);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, token.name()));
    let tip = match () {
        _ if token == Token::Subfolder => "What comes before it becomes a folder. You can also type \\ or /".to_owned(),
        _ if is_dead => names::about_dead(&[token]),
        _ if value.is_empty() => "The photo in the example has no such data, others have".to_owned(),
        _ => format!("Add {}", token.name()),
    };
    (response.on_hover_cursor(CursorIcon::Grab).on_hover_text(tip), format)
}

fn format_button(ui: &mut Ui, example: &str, format: &str, is_on: bool) -> bool {
    let p = palette(ui.ctx());
    let color = if is_on { p.background } else { p.text };
    let text = ui.painter().layout_no_wrap(example.to_owned(), regular(12.0), color);
    let (rect, response) = ui.allocate_exact_size(text.size() + vec2(16.0, 6.0), Sense::click());
    let fill = match () {
        _ if is_on => p.accent,
        _ if response.hovered() => p.muted.gamma_multiply(0.45),
        _ => p.line,
    };
    ui.painter().rect_filled(rect, 6, fill);
    ui.painter().galley(rect.center() - text.size() / 2.0, text, color);
    theme::focus_ring(ui, &response, rect, 6);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_on, example));
    let tip = match format {
        "" => "Full name",
        "short" => "Shorter",
        "letters" => "Only the letters",
        "word" => "Only the word",
        other => other,
    };
    response.on_hover_text(tip).clicked()
}

/// A path in which the new name stands out: what is before it, its folders,
/// the name and its ending. Wraps where it has to.
pub fn path_words(ui: &Ui, before: &str, folders: &str, stem: &str, ending: &str, size: f32) -> LayoutJob {
    let p = palette(ui.ctx());
    let mut job = LayoutJob::default();
    let mut add = |text: &str, font, color: Color32| job.append(text, 0.0, TextFormat::simple(font, color));
    add(before, regular(size), p.muted);
    add(folders, regular(size), p.text);
    if stem.is_empty() {
        add("?", regular(size), p.muted);
    } else {
        add(stem, bold(size), p.text);
        add(ending, regular(size), p.muted);
    }
    job.wrap = TextWrapping { max_width: ui.available_width(), break_anywhere: true, ..TextWrapping::default() };
    job
}
