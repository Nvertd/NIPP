//! The filters at the left.

use egui::{Id, Key, Modifiers, Rect, RectAlign, ScrollArea, Sense, Stroke, Ui, Vec2, vec2};

use crate::app::{App, Pop};
use crate::filter::Attr;
use crate::icons::{Icon, paint_star};
use crate::keys::Action;
use crate::marks::Tag;
use crate::theme::{self, Btn, DARK_TEXT, LAMP, Look, bold, palette, regular, title};

const ROW: f32 = 23.0;
/// Where the lamp of each line is, from the right edge.
const LAMP_AT: f32 = 10.0;

impl App {
    pub fn show_filters(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut list_button = None;
        let mut rules_button = None;
        ui.horizontal(|ui| {
            title(ui, "Filters");
            ui.with_layout(theme::row_layout_right(), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(ui, Icon::Panel, &self.settings.keys.tip("Hide filters", Action::Filters))
                    .clicked()
                {
                    self.settings.show_filters = false;
                }
                let open = self.pop == Some(Pop::FilterList);
                list_button =
                    Some(theme::icon_button_with(ui, Icon::Dots, "Choose filters", theme::CONTROL, open, false));
            });
        });
        let is_on = self.cull.filters.is_on();
        ui.add_enabled_ui(is_on, |ui| {
            let look = if is_on { Look::Set(LAMP, DARK_TEXT) } else { Look::Plain };
            if Btn::new("Clear filters")
                .icon(Icon::Cross)
                .icon_size(12.0)
                .small()
                .look(look)
                .width(ui.available_width())
                .show(ui)
                .clicked()
            {
                self.clear_filters();
            }
        });

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().interact_size.y = theme::FIELD;
            let beyond = self.cull.filters.beyond_panel(&self.settings.filters_shown);
            let button = 100.0;
            let size = vec2(ui.available_width() - button - 6.0, theme::FIELD);
            let field = theme::icon_field(ui, Icon::Find, &mut self.cull.filters.text, "Search", size);
            if field.changed() {
                self.filters_changed();
            }
            field.on_hover_text("Search file names and keywords");
            let tip = match beyond {
                0 => "Set filters rule by rule".to_owned(),
                1 => "1 rule on that the panel does not show".to_owned(),
                n => format!("{n} rules on that the panel does not show"),
            };
            rules_button = Some(advanced_button(ui, button, self.pop == Some(Pop::Rules), beyond > 0, &tip));
        });

        let list = Rect::from_min_max(ui.cursor().min, ui.max_rect().max + vec2(6.0, 0.0));
        theme::area(ui, list, egui::Layout::top_down(egui::Align::Min), |ui| {
            ScrollArea::vertical().id_salt("filters").auto_shrink(false).show(ui, |ui| self.filter_list(ui));
        });
        if let Some(button) = list_button {
            self.popup(Pop::FilterList, &button, RectAlign::BOTTOM_END, 250.0, |app, ui| app.filter_choices(ui));
        }
        if let Some(button) = rules_button {
            if button.clicked() && self.pop != Some(Pop::Rules) && self.cull.filters.rules.is_empty() {
                self.cull.filters.rules.push(crate::filter::Rule::new(Attr::Name));
            }
            self.popup(Pop::Rules, &button, RectAlign::BOTTOM_START, 540.0, |app, ui| app.rules(ui));
        }
    }

    pub fn clear_filters(&mut self) {
        self.cull.filters.clear();
        self.filters_changed();
    }

    fn filter_list(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let shown: Vec<Attr> =
            self.settings.filter_order.iter().copied().filter(|a| self.settings.filters_shown.contains(a)).collect();
        let drag_id = Id::unique("dragged filter");
        let dragged: Option<Attr> = ui.data(|d| d.get_temp::<Option<Attr>>(drag_id)).flatten();
        let mut heads = Vec::new();
        let mut now_dragged = None;
        let p = palette(ui.ctx());
        let width = ui.available_width() - 8.0;

        // those that only matter now and then stay at the top
        let extras = self.extra_filters();
        let extras: Vec<Attr> = extras.into_iter().filter(|a| !self.settings.more.extras_hidden.contains(a)).collect();
        for (n, attr) in extras.iter().chain(&shown).copied().enumerate() {
            if n > 0 {
                let (line, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
                ui.painter().rect_filled(line, 0, p.line.gamma_multiply(0.6));
            }
            ui.add_space(4.0);
            let ticks = self.cull.filters.ticks(attr).to_vec();
            let is_extra = n < extras.len();
            let n = n.saturating_sub(extras.len());
            let folds = if is_extra { &self.settings.more.extras_folded } else { &self.settings.filters_folded };
            let folded = folds.contains(&attr);
            let sense = if is_extra { Sense::click() } else { Sense::click_and_drag() };
            let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), sense);
            if dragged == Some(attr) {
                let around = Stroke::new(1.5, p.accent);
                ui.painter().rect(rect, 8, p.raised, around, egui::StrokeKind::Inside);
            }
            let arrow = Rect::from_center_size(rect.left_center() + vec2(7.0, 0.0), Vec2::splat(13.0));
            if folded || dragged.is_some() {
                // the same arrow, turned
                let c = arrow.center();
                let points = vec![c + vec2(-1.6, -3.8), c + vec2(2.2, 0.0), c + vec2(-1.6, 3.8)];
                ui.painter().line(points, Stroke::new(1.2, p.muted));
            } else {
                Icon::Down.paint(ui.painter(), arrow, p.muted);
            }
            let name = theme::fit_text(ui.painter(), attr.name(), bold(14.0), p.text, width - 60.0);
            ui.painter().galley(rect.left_center() + vec2(20.0, -name.size().y / 2.0), name, p.text);
            if !is_extra && (response.hovered() || response.has_focus() || dragged == Some(attr)) {
                let grip = Rect::from_center_size(rect.right_center() - vec2(28.0, 0.0), Vec2::splat(15.0));
                Icon::Grip.paint(ui.painter(), grip, p.muted);
            }
            if !ticks.is_empty() {
                lamp(ui, rect);
            }
            theme::focus_ring(ui, &response, rect, 6);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, !folded, format!("{} filter", attr.name()))
            });
            if response.clicked() {
                let s = &mut self.settings;
                let folds = if is_extra { &mut s.more.extras_folded } else { &mut s.filters_folded };
                folds.retain(|a| *a != attr);
                if !folded {
                    folds.push(attr);
                }
            }
            if response.has_focus() && !is_extra {
                let moved = ui.input_mut(|i| {
                    i.consume_key(Modifiers::ALT, Key::ArrowDown) as isize
                        - i.consume_key(Modifiers::ALT, Key::ArrowUp) as isize
                });
                if moved != 0 {
                    let to = n.saturating_add_signed(moved).min(shown.len() - 1);
                    self.move_filter(&shown, attr, to);
                }
            }
            if response.dragged() {
                now_dragged = Some(attr);
            }
            if !is_extra {
                heads.push(rect);
                response.on_hover_text("Drag to move. Alt+Up and Alt+Down also work.");
            }

            // everything folds while dragging, so that filters are easy to pass
            if !folded && dragged.is_none() {
                let values = self.cull.values.get(&attr).cloned().unwrap_or_default();
                for (value, count) in values {
                    let on = ticks.contains(&value);
                    if filter_value(ui, width, attr, &value, count, on) {
                        self.cull.filters.flip(attr, &value);
                        self.filters_changed();
                    }
                }
            }
            ui.add_space(4.0);
        }

        if let (Some(attr), Some(pointer)) = (now_dragged, ui.input(|i| i.pointer.interact_pos())) {
            if dragged.is_some() {
                let to = heads.iter().filter(|r| r.center().y < pointer.y).count();
                let from = shown.iter().position(|a| *a == attr).unwrap_or(0);
                // counted without the dragged one
                let to = if to > from { to - 1 } else { to };
                if to != from {
                    self.move_filter(&shown, attr, to);
                }
                let view = ui.clip_rect();
                if pointer.y < view.top() + 20.0 {
                    ui.scroll_with_delta(vec2(0.0, 12.0));
                } else if pointer.y > view.bottom() - 20.0 {
                    ui.scroll_with_delta(vec2(0.0, -12.0));
                }
            }
            ui.request_repaint();
        }
        ui.data_mut(|d| d.insert_temp(drag_id, now_dragged));
    }

    /// Filters for several cards or folders, when they can tell photos apart.
    pub fn extra_filters(&self) -> Vec<Attr> {
        let has_twins = self.cull.count_twins() > 0;
        let is_there = |attr: &Attr| if *attr == Attr::Twins { has_twins } else { self.cull.is_mixed() };
        Attr::EXTRAS.into_iter().filter(is_there).collect()
    }

    /// Moves a filter among those shown. Hidden ones keep their places.
    fn move_filter(&mut self, shown: &[Attr], attr: Attr, to: usize) {
        let mut order = shown.to_vec();
        order.retain(|a| *a != attr);
        order.insert(to.min(order.len()), attr);
        let mut next = order.into_iter();
        for slot in &mut self.settings.filter_order {
            if shown.contains(slot) {
                *slot = next.next().unwrap_or(*slot);
            }
        }
    }
}

fn lamp(ui: &Ui, rect: Rect) {
    let at = rect.right_center() - vec2(LAMP_AT, 0.0);
    ui.painter().circle_filled(at, 6.0, LAMP.gamma_multiply(0.25));
    ui.painter().circle_filled(at, 3.5, LAMP);
}

/// A value to tick. Returns whether it was clicked.
fn filter_value(ui: &mut Ui, width: f32, attr: Attr, value: &str, count: usize, on: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    if on || response.hovered() {
        ui.painter().rect_filled(rect, 7, if on { p.line } else { p.raised });
    }
    let fade = if count == 0 && !on { 0.5 } else { 1.0 };
    let color = if on || response.hovered() { p.text } else { p.muted }.gamma_multiply(fade);
    let left = rect.left_center() + vec2(8.0, 0.0);
    let stars = value.chars().next().and_then(|c| c.to_digit(10)).filter(|_| attr == Attr::Rating);
    if let Some(stars) = stars {
        for i in 0..stars {
            let at = Rect::from_center_size(left + vec2(6.5 + 13.0 * i as f32, 0.0), Vec2::splat(13.0));
            paint_star(ui.painter(), at, p.pick.gamma_multiply(fade));
        }
    } else {
        let mut x = 0.0;
        if attr == Attr::Color {
            let dot = Rect::from_center_size(left + vec2(6.0, 0.0), Vec2::splat(12.0));
            match Tag::from_name(value) {
                Some(tag) => _ = ui.painter().rect_filled(dot, 4, tag.color().gamma_multiply(fade)),
                None => {
                    _ = ui.painter().rect_stroke(dot, 4, Stroke::new(1.5, p.muted), egui::StrokeKind::Inside);
                }
            }
            x = 19.0;
        }
        let text = theme::fit_text(ui.painter(), value, regular(13.0), color, width - x - 60.0);
        ui.painter().galley(left + vec2(x, -text.size().y / 2.0), text, color);
    }
    let number = theme::layout_text(ui, count.to_string(), regular(13.0));
    let at = rect.right_center() - vec2(LAMP_AT + 10.0 + number.size().x, number.size().y / 2.0);
    ui.painter().galley(at, number, p.muted.gamma_multiply(fade));
    if on {
        lamp(ui, rect);
    }
    theme::focus_ring(ui, &response, rect, 7);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("{}: {value}, {count}", attr.name()))
    });
    response.clicked()
}

fn advanced_button(ui: &mut Ui, width: f32, open: bool, lit: bool, tip: &str) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, theme::FIELD), Sense::click());
    let fill = match (open, response.hovered()) {
        (true, _) => p.line,
        (false, true) => p.raised,
        _ => p.surface,
    };
    ui.painter().rect(rect, 9, fill, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let icon = Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), Vec2::splat(14.0));
    Icon::Rules.paint(ui.painter(), icon, p.text);
    let at = rect.left_center() + vec2(24.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, "Advanced", bold(13.0), p.text);
    if lit {
        ui.painter().circle_filled(rect.right_center() - vec2(8.5, 0.0), 3.5, LAMP);
    }
    theme::focus_ring(ui, &response, rect, 7);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Advanced filters"));
    response.on_hover_text(tip)
}
