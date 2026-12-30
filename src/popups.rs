//! What the popups on the buttons hold.

use egui::{Id, Key, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2, vec2};

use crate::app::App;
use crate::facts;
use crate::filter::{Attr, Kind, Op, Rule, counts};
use crate::group::{self, Likeness, Window};
use crate::icons::Icon;
use crate::marks::Tag;
use crate::places;
use crate::settings::{GoTo, Sort, Summary};
use crate::theme::{self, Btn, Label, caption, palette, regular, title};
use crate::viewer::Target;

impl App {
    pub fn summary_choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        title(ui, "Show in the summary");
        for (which, name) in Summary::ALL {
            let mut on = self.settings.summary.contains(&which);
            if theme::small_switch(ui, &mut on, name) {
                self.settings.summary.retain(|s| *s != which);
                if on {
                    self.settings.summary.push(which);
                }
            }
        }
    }

    pub fn sort_choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (sort, name) in Sort::ALL {
            if menu_item(ui, name, self.settings.sort == sort) {
                self.settings.sort = sort;
                self.cull.arrange(&self.settings);
                self.pop = None;
            }
        }
    }

    pub fn magnify_choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.add_space(4.0);
            title(ui, "Size");
        });
        let now = (self.settings.magnify * 100.0).round() as u32;
        for size in [50, 100, 200, 400] {
            if menu_item(ui, &format!("{size}%"), now == size) {
                self.set_magnify(size);
                self.pop = None;
            }
        }
        ui.horizontal(|ui| {
            ui.add_space(5.0);
            let id = Id::unique("magnify text");
            let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| now.to_string());
            let field = theme::text_field(ui, &mut text, "", vec2(74.0, 34.0));
            ui.label("%");
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Ok(size) = text.trim().trim_end_matches('%').parse::<f32>() {
                    self.set_magnify(size.round() as u32);
                    self.pop = None;
                }
                ui.data_mut(|d| d.remove::<String>(id));
            } else if field.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
        });
        self.magnify_target(ui);
    }

    /// Where on the photo to magnify: a spot on the grid, or the mouse.
    fn magnify_target(&mut self, ui: &mut Ui) {
        ui.add_space(5.0);
        theme::separator(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.add_space(4.0);
            title(ui, "Where");
        });
        let p = palette(ui.ctx());
        let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), 94.0), Sense::hover());
        let photo = Rect::from_center_size(space.center(), vec2(108.0, 72.0));
        let line = Stroke::new(1.5, p.muted);
        ui.painter().rect_stroke(photo, 0, line, egui::StrokeKind::Middle);
        ui.painter().vline(photo.center().x, photo.y_range(), line);
        ui.painter().hline(photo.x_range(), photo.center().y, line);
        const NAMES: [[&str; 3]; 3] = [
            ["Top left corner", "Top edge", "Top right corner"],
            ["Left edge", "Center", "Right edge"],
            ["Bottom left corner", "Bottom edge", "Bottom right corner"],
        ];
        for (row, names) in NAMES.iter().enumerate() {
            for (column, name) in names.iter().enumerate() {
                let spot = Target::Spot(column as u8, row as u8);
                let on = self.settings.magnify_to == spot;
                let at = photo.min + photo.size() * vec2(column as f32, row as f32) / 2.0;
                let area = Rect::from_center_size(at, vec2(36.0, 30.0)).intersect(space);
                let response = ui.interact(area, ui.scope_id().with((row, column)), Sense::click());
                let hovered = response.hovered();
                let radius = if on {
                    7.0
                } else if hovered {
                    6.0
                } else {
                    4.5
                };
                ui.painter().circle_filled(at, radius + 2.5, p.surface);
                let color = if on {
                    p.pick
                } else if hovered {
                    p.text
                } else {
                    p.muted
                };
                ui.painter().circle_filled(at, radius, color);
                theme::focus_ring(ui, &response, Rect::from_center_size(at, Vec2::splat(18.0)), 9);
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
                if response.on_hover_text(*name).clicked() {
                    self.settings.magnify_to = spot;
                }
            }
        }
        if menu_item(ui, "Mouse pointer", self.settings.magnify_to == Target::Pointer) {
            self.settings.magnify_to = Target::Pointer;
        }
    }

    fn set_magnify(&mut self, percent: u32) {
        self.settings.magnify = percent.clamp(5, 800) as f32 / 100.0;
        self.cull_page.resize_zoom(self.settings.magnify);
        self.convert.resize_zoom(self.settings.magnify);
    }

    pub fn advance_choices(&mut self, ui: &mut Ui) {
        let a = &mut self.settings.advance;
        title(ui, "Go on after");
        let mut choices = [
            (&mut a.after_keep, "Keep"),
            (&mut a.after_reject, "Reject"),
            (&mut a.after_stars, "Stars"),
            (&mut a.after_color, "Color tag"),
            (&mut a.after_keyword, "Keyword"),
        ];
        for pair in choices.chunks_mut(2) {
            ui.horizontal(|ui| {
                for (i, (on, name)) in pair.iter_mut().enumerate() {
                    let at = ui.max_rect().left() + 145.0 * i as f32;
                    ui.add_space((at - ui.cursor().left()).max(0.0));
                    theme::switch(ui, on, name);
                }
            });
        }
        ui.add_space(4.0);
        title(ui, "Go to");
        let choices = [(GoTo::Photo, Label::Text("Next photo"), ""), (GoTo::Group, Label::Text("Next group"), "")];
        if let Some(to) = theme::segment(ui, "go to", a.to, &choices, Some(ui.available_width())) {
            a.to = to;
        }
        ui.add_space(4.0);
        ui.add_enabled_ui(a.to == GoTo::Photo, |ui| {
            theme::switch(ui, &mut a.into_next_group, "At the end of a group, go on to the next");
        });
    }

    pub fn filter_choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut all = self.cull.filters.match_all;
        if theme::small_switch(ui, &mut all, "Match all filters, not any") {
            self.cull.filters.match_all = all;
            self.filters_changed();
        }
        ui.add_space(4.0);
        title(ui, "Show these filters");
        let height = (ui.ctx().content_rect().height() - 260.0).max(120.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            for attr in self.extra_filters() {
                let mut on = !self.settings.more.extras_hidden.contains(&attr);
                if theme::small_switch(ui, &mut on, attr.name()) {
                    self.settings.more.extras_hidden.retain(|a| *a != attr);
                    if !on {
                        self.settings.more.extras_hidden.push(attr);
                    }
                }
            }
            for attr in Attr::PANEL {
                let mut on = self.settings.filters_shown.contains(&attr);
                if theme::small_switch(ui, &mut on, attr.name()) {
                    self.settings.filters_shown.retain(|a| *a != attr);
                    if on {
                        self.settings.filters_shown.push(attr);
                    }
                }
            }
        });
        caption(ui, "Drag a filter by its name to move it.");
    }

    pub fn filters_changed(&mut self) {
        self.cull.arrange(&self.settings);
        self.cull.settle(self.cull_page.photo_view);
    }

    // ---- several cards or folders

    pub fn source_choices(&mut self, ui: &mut Ui) {
        let are_cards = self.places.iter().all(|p| p.kind == places::Kind::Card);
        let many = self.places.len();
        ui.spacing_mut().item_spacing.y = 8.0;
        title(ui, format!("{many} {} together", if are_cards { "cards" } else { "folders" }));
        let clocks = self.clocks();
        for (place, clock) in self.places.clone().iter().zip(clocks) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                crate::home::paint_badge(ui.painter(), badge.translate(vec2(0.0, 2.0)), &place.badge, place.color());
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    title(ui, place.name.as_str()).on_hover_text(place.path.display().to_string());
                    let (photos, twins) = self.cull.count_from(place.index);
                    let mut text = facts::count(photos, "photo");
                    if twins > 0 {
                        text += &format!(
                            ", {twins} also {}",
                            if are_cards { "on another card" } else { "in another folder" }
                        );
                    }
                    if clock != 0 {
                        text += &format!(", times {}", moved_by(clock));
                    }
                    caption(ui, text);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.weak("Add");
                        let mut parts = [clock / 3600, clock % 3600 / 60, clock % 60];
                        let mut changed = false;
                        for (part, (unit, most)) in parts.iter_mut().zip([("h", 99_999), ("min", 59), ("s", 59)]) {
                            let id = format!("{unit} to add to the times of {}", place.name);
                            changed |= ui.push_id(id, |ui| theme::number(ui, part, -most..=most, 62.0)).inner;
                            ui.weak(unit);
                        }
                        if changed {
                            self.set_clock(place.index, parts[0] * 3600 + parts[1] * 60 + parts[2]);
                        }
                        if clock != 0
                            && theme::icon_button_with(ui, Icon::Reset, "Back to 0", 26.0, false, false).clicked()
                        {
                            self.set_clock(place.index, 0);
                        }
                    });
                });
            });
        }
        caption(
            ui,
            "For a camera whose clock was wrong. Photos sort by the corrected time, and renaming uses it. The files \
             keep their own.",
        );

        let photos = &self.cull.photos;
        let mut pair: Vec<(usize, f64)> =
            self.cull.targets().iter().map(|i| (photos[*i].place.index, photos[*i].own_time)).collect();
        pair.sort_by_key(|(place, _)| *place);
        let shift = match pair[..] {
            [(first, a), (second, b)] if first != second => {
                Some((second, self.clocks()[first] + (a.round() - b.round()) as i64))
            }
            _ => None,
        };
        ui.add_enabled_ui(shift.is_some(), |ui| {
            let tip = if shift.is_some() {
                "Sets the clock of the second to match the first"
            } else {
                if cfg!(target_os = "macos") { "Select one photo from each first, with Cmd+click" } else { "Select one photo from each first, with Ctrl+click" }
            };
            let button = Btn::new("The 2 selected photos show the same moment").small().tip(tip).show(ui);
            if let Some((place, seconds)) = shift
                && button.clicked()
            {
                self.set_clock(place, seconds);
            }
        });

        let twins = self.cull.count_twins();
        if twins > 0 {
            theme::separator(ui);
            let mut once = self.settings.more.twins_once;
            let text =
                format!("Show a photo that is {} once", if are_cards { "on two cards" } else { "in two folders" });
            if theme::switch(ui, &mut once, &text) {
                self.settings.more.twins_once = once;
                self.cull.regroup(&self.settings);
            }
            let note = if once { " Marks are saved with the first one only." } else { "" };
            let text = format!("{} on both, with the same name, time and size.{note}", facts::count(twins, "photo"));
            caption(ui, text);
        }
    }

    // ---- grouping

    pub fn grouping_choices(&mut self, ui: &mut Ui) {
        let mut g = self.settings.groups.clone();
        let p = palette(ui.ctx());
        let mut note = facts::grouping(&self.cull.grouping, g.groups);
        if !self.settings.grouping {
            note += " Grouping is turned off.";
        }
        egui::Frame::new().fill(p.background).corner_radius(10).inner_margin(egui::Margin::symmetric(13, 9)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(note).font(regular(13.0)));
            },
        );
        let height = (ui.ctx().content_rect().height() - 250.0).max(160.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            let about = "Stacks and single photos of the same scene become one group.";
            kind(ui, Icon::Scene, "Groups", about, Some(&mut g.groups), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Likeness");
                    ui.weak("Loose");
                    let mut like = g.group_likeness as f32;
                    theme::slider(ui, &mut like, 30.0..=100.0, 5.0, 170.0);
                    g.group_likeness = like as u8;
                    ui.weak("Strict");
                });
                ui.horizontal(|ui| {
                    ui.label("Taken within");
                    let new = theme::dropdown(ui, "window", g.group_window, &Window::ALL, vec2(140.0, 32.0));
                    g.group_window = new.unwrap_or(g.group_window);
                });
                theme::small_switch(ui, &mut g.split_on_lens, "New group when the lens changes");
            });
            ui.add_space(4.0);
            let start = ui.cursor().top();
            egui::Frame::new().inner_margin(egui::Margin { left: 36, ..Default::default() }).show(ui, |ui| {
                title(ui, if g.groups { "Stacks inside each group" } else { "Stacks, without groups" });
                caption(
                    ui,
                    "Photos shot as one set, found from what the camera saved. If a set fits more than one kind, it \
                     counts as a burst last.",
                );
                let about = "From the camera's burst counter.";
                kind(ui, Icon::Stack, "Bursts", about, Some(&mut g.bursts), |ui| {
                    theme::small_switch(ui, &mut g.burst_fallback, "If there is no counter, use time and likeness");
                    ui.add_enabled_ui(g.burst_fallback, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Longest gap");
                            theme::number(ui, &mut g.burst_gap, 0..=30, 50.0);
                            ui.weak("s");
                            ui.add_space(8.0);
                            ui.label("Likeness");
                            let new =
                                theme::dropdown(ui, "likeness", g.burst_likeness, &Likeness::ALL, vec2(100.0, 32.0));
                            g.burst_likeness = new.unwrap_or(g.burst_likeness);
                        });
                    });
                });
                let about = "From the camera's bracketing mode.";
                kind(ui, Icon::Bracket, "Exposure brackets", about, Some(&mut g.brackets), |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Smallest step");
                        let steps = [(3, "0.3 EV"), (7, "0.7 EV"), (10, "1 EV"), (30, "3 EV")];
                        let new = theme::dropdown(ui, "step", g.bracket_step, &steps, vec2(90.0, 32.0));
                        g.bracket_step = new.unwrap_or(g.bracket_step);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Longest gap");
                        theme::number(ui, &mut g.bracket_gap, 0..=60, 50.0);
                        ui.weak("s");
                    });
                });
                kind(ui, Icon::Panorama, "Panoramas", "Comes in a later version.", None, |_| {});
                kind(ui, Icon::Focus, "Focus stacks", "Comes in a later version.", None, |_| {});
            });
            if g.groups {
                // shows that stacks are inside the groups
                let end = ui.min_rect().bottom() - 40.0;
                let x = ui.min_rect().left() + 17.0;
                ui.painter().vline(x, start..=end, Stroke::new(2.0, p.line));
            }
        });
        if Btn::new("Reset to defaults").small().show(ui).clicked() {
            g = group::Settings::default();
        }
        if g != self.settings.groups {
            self.settings.groups = g;
            self.cull.regroup(&self.settings);
        }
    }

    // ---- filter rules

    pub fn rules(&mut self, ui: &mut Ui) {
        let mut filters = self.cull.filters.clone();
        let mut changed = false;
        ui.horizontal(|ui| {
            title(ui, "Match");
            let choices = [(true, Label::Text("All rules"), ""), (false, Label::Text("Any rule"), "")];
            if let Some(all) = theme::segment(ui, "match", filters.match_all, &choices, None) {
                filters.match_all = all;
                changed = true;
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                let text = if filters.rules.iter().any(Rule::is_whole) {
                    format!("{} of {} photos shown", self.cull.order.len(), self.cull.count())
                } else {
                    "No rules on yet".to_owned()
                };
                ui.label(RichText::new(text).font(regular(13.0)).weak());
            });
        });
        let height = (ui.ctx().content_rect().height() - 330.0).max(160.0);
        let mut remove = None;
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            for (i, rule) in filters.rules.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    let (did_change, removed) = self.rule(ui, rule);
                    changed |= did_change;
                    if removed {
                        remove = Some(i);
                    }
                });
            }
        });
        if let Some(i) = remove {
            filters.rules.remove(i);
            changed = true;
        }
        ui.horizontal(|ui| {
            if Btn::new("Add rule").icon(Icon::Plus).icon_size(15.0).show(ui).clicked() {
                filters.rules.push(Rule::new(Attr::Name));
                changed = true;
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                ui.add_enabled_ui(!filters.rules.is_empty(), |ui| {
                    if Btn::new("Clear rules").show(ui).clicked() {
                        filters.rules.clear();
                        changed = true;
                    }
                });
            });
        });
        // opening a list of choices changes nothing that is shown
        self.cull.filters = filters;
        if changed {
            self.filters_changed();
        }
    }

    /// One line: attribute, condition and value. Returns whether it changed,
    /// and whether it is to be removed.
    fn rule(&self, ui: &mut Ui, rule: &mut Rule) -> (bool, bool) {
        let mut changed = false;
        let mut removed = false;
        let width = ui.available_width() - 30.0 - 3.0 * 6.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let attrs: Vec<(Attr, &str)> =
                Attr::RULES.iter().chain(&self.extra_filters()).map(|a| (*a, a.name())).collect();
            if let Some(attr) = theme::dropdown(ui, "attribute", rule.attr, &attrs, vec2(width * 0.37, 32.0)) {
                rule.set_attr(attr);
                changed = true;
            }
            if let Some(op) = theme::dropdown(ui, "op", rule.op, &Op::all_for(rule.attr), vec2(width * 0.33, 32.0)) {
                rule.set_op(op);
                changed = true;
            }
            let size = vec2(width * 0.30, 32.0);
            if rule.op.is_choice() {
                let text = if rule.choices.is_empty() { "Choose ...".to_owned() } else { rule.choices.join(", ") };
                if choice_button(ui, &text, size, rule.open) {
                    rule.open = !rule.open;
                }
            } else {
                let is_wrong = !rule.text.trim().is_empty() && !rule.is_whole();
                let field = theme::text_field(ui, &mut rule.text, rule.attr.example(), size);
                changed |= field.changed();
                if is_wrong {
                    let stroke = Stroke::new(1.5, palette(ui.ctx()).reject);
                    ui.painter().rect_stroke(field.rect, 7, stroke, egui::StrokeKind::Inside);
                    let wanted = match rule.attr.kind() {
                        Kind::Date => "A date such as 2026-12-31",
                        Kind::Time => "A time such as 18:30",
                        _ => "A number",
                    };
                    field.on_hover_text(wanted);
                }
            }
            removed = theme::icon_button_with(ui, Icon::Cross, "Remove this rule", 30.0, false, false).clicked();
        });
        if rule.op.is_choice() && rule.open {
            let live = self.cull.live().map(|i| &self.cull.photos[i]);
            let values = counts(rule.attr, live, &rule.choices);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                for (value, _) in values {
                    let on = rule.choices.contains(&value);
                    if chip(ui, &value, on, Tag::from_name(&value)) {
                        if on {
                            rule.choices.retain(|c| *c != value);
                        } else {
                            rule.choices.push(value);
                        }
                        changed = true;
                    }
                }
            });
        }
        (changed, removed)
    }
}

/// "+1 h 5 min", in words short enough for a line.
fn moved_by(seconds: i64) -> String {
    let size = seconds.unsigned_abs();
    let parts = [(size / 3600, "h"), (size % 3600 / 60, "min"), (size % 60, "s")];
    let parts: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n} {unit}")).collect();
    format!("{}{}", if seconds < 0 { "-" } else { "+" }, parts.join(" "))
}

/// A line of a menu. Returns whether it was clicked.
fn menu_item(ui: &mut Ui, text: &str, on: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 33.0), Sense::click());
    if on || response.hovered() {
        ui.painter().rect_filled(rect, 8, if on { p.line } else { p.raised });
    }
    let at = rect.left_center() + vec2(11.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, text, theme::bold(14.0), p.text);
    theme::focus_ring(ui, &response, rect, 8);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::MenuItem, true, on, text));
    response.clicked()
}

/// A kind of stack or group with its settings. Without a switch it is one
/// that can't be used yet.
fn kind(ui: &mut Ui, icon: Icon, name: &str, about: &str, on: Option<&mut bool>, settings: impl FnOnce(&mut Ui)) {
    let p = palette(ui.ctx());
    let frame = egui::Frame::new()
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 9));
    ui.add_enabled_ui(on.is_some(), |ui| {
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0;
            let is_on = on.as_deref().copied().unwrap_or(false);
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 26.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                icon.paint(ui.painter(), rect, p.pick.gamma_multiply(if on.is_some() { 1.0 } else { 0.5 }));
                title(ui, name);
                if let Some(on) = on {
                    ui.with_layout(theme::row_layout_right(), |ui| theme::switch(ui, on, ""));
                }
            });
            caption(ui, about);
            ui.add_enabled_ui(is_on, settings);
        });
    });
}

/// Opens the list of choices of a rule.
fn choice_button(ui: &mut Ui, text: &str, size: Vec2, open: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect(rect, 10, p.background, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let galley = theme::fit_text(ui.painter(), text, regular(13.0), p.text, size.x - 36.0);
    ui.painter().galley(rect.left_center() + vec2(9.0, -galley.size().y / 2.0), galley, p.text);
    let arrow = Rect::from_center_size(rect.right_center() - vec2(15.0, 0.0), Vec2::splat(14.0));
    if open {
        Icon::Cross.paint(ui.painter(), arrow, p.muted);
    } else {
        Icon::Down.paint(ui.painter(), arrow, p.muted);
    }
    theme::focus_ring(ui, &response, rect, 10);
    response.on_hover_text(text).clicked()
}

fn chip(ui: &mut Ui, text: &str, on: bool, tag: Option<Tag>) -> bool {
    let p = palette(ui.ctx());
    let galley = theme::layout_text(ui, text, regular(12.5));
    let dot = if tag.is_some() { 17.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + dot + 18.0, 25.0), Sense::click());
    let (fill, line) = match (on, response.hovered()) {
        (true, _) => (p.line, p.accent),
        (false, true) => (p.raised, p.line),
        _ => (p.surface, p.line),
    };
    ui.painter().rect(rect, 7, fill, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    if let Some(tag) = tag {
        let at = Rect::from_center_size(rect.left_center() + vec2(14.5, 0.0), Vec2::splat(11.0));
        ui.painter().rect_filled(at, 3, tag.color());
    }
    let color = if on || response.hovered() { p.text } else { p.muted };
    ui.painter().galley(rect.left_center() + vec2(9.0 + dot, -galley.size().y / 2.0), galley, color);
    theme::focus_ring(ui, &response, rect, 7);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, text));
    response.clicked()
}
