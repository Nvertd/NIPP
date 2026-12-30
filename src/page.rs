//! The Photos page: its sections and how they share the window, the bar above
//! the photos, the marking bar, and the two strips.

use egui::{
    Align, CursorIcon, Id, Key, Pos2, Rect, RectAlign, RichText, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2,
};

use crate::app::{App, Pop};
use crate::cards::{self, Cards, Unit};
use crate::cull::{Change, Cull};
use crate::data_line::DataLine;
use crate::dialogs::centered;
use crate::facts::{self, count};
use crate::grid::Grid;
use crate::icons::{Icon, paint_star};
use crate::keys::Action;
use crate::marks::{Flag, Tag};
use crate::more::FILM;
use crate::settings::{BOTTOM, LEFT, RIGHT, Settings, Sort};
use crate::theme::{self, Btn, GAP, Label, Look, bold, palette, title};
use crate::viewer::{Viewer, Zoom};

#[derive(Default)]
pub struct CullPage {
    pub photo_view: bool,
    pub data: DataLine,
    pub zoom: Option<Zoom>,
    viewer: Viewer,
    pub grid: Grid,
    keyword: String,
    /// What the strips last scrolled to.
    strip_shown: Option<(usize, u32)>,
    groups_shown: Option<(usize, u32)>,
}

impl CullPage {
    pub fn reset(&mut self) {
        let photo_view = std::mem::take(&mut self.photo_view);
        let mut data = std::mem::take(&mut self.data);
        data.reset();
        *self = CullPage { photo_view, data, ..CullPage::default() };
    }

    pub fn is_boxing(&self) -> bool {
        self.grid.is_boxing()
    }

    pub fn move_rows(&mut self, cull: &mut Cull, by: isize) {
        self.grid.move_rows(cull, by);
    }

    pub fn move_pages(&mut self, cull: &mut Cull, by: isize) {
        self.grid.move_pages(cull, by);
    }

    pub fn toggle_zoom(&mut self, settings: &Settings, pointer: Option<Pos2>) {
        if self.photo_view {
            self.viewer.zoom = self.zoom;
            self.viewer.toggle(settings.magnify, settings.magnify_to, pointer);
            self.zoom = self.viewer.zoom;
        }
    }

    /// After another magnify size was picked.
    pub fn resize_zoom(&mut self, scale: f32) {
        if let Some(zoom) = &mut self.zoom {
            zoom.scale = scale;
        }
    }
}

/// Which line between sections is dragged.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Bottom,
}

impl App {
    pub fn show_photos(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        if self.cull.is_empty() {
            ui.painter().rect_filled(area, 14, p.surface);
            return centered(ui, area, |ui| {
                ui.label(RichText::new("No photos left in this folder").font(theme::heavy(22.0)));
                ui.add_space(4.0);
                if Btn::new("Home").look(Look::Primary).show(ui).clicked() {
                    self.go_home();
                }
            });
        }
        let photo_view = self.cull_page.photo_view;
        let shows_left = self.settings.show_filters;
        let shows_right = photo_view && self.settings.show_groups;
        let shows_bottom = photo_view && self.settings.grouping && self.cull.current.is_some();

        // the middle keeps some room, whatever the sizes are set to
        let mut left = if shows_left { self.settings.left } else { 0.0 };
        let mut right = if shows_right { self.settings.right } else { 0.0 };
        let mut over = left + right + 430.0 - area.width();
        if over > 0.0 && shows_right {
            let less = (right - over).max(112.0);
            over -= right - less;
            right = less;
        }
        if over > 0.0 && shows_left {
            left = (left - over).max(170.0);
        }
        let bottom = if shows_bottom { self.settings.bottom.min((area.height() - 300.0).max(100.0)) } else { 0.0 };

        let mut middle = area;
        if shows_left {
            let rect = area.with_max_x(area.left() + left);
            middle.min.x = rect.right() + GAP;
            theme::section(ui, rect, |ui| self.show_filters(ui));
            self.splitter(ui, Side::Left, Rect::from_x_y_ranges(rect.right()..=middle.left(), area.y_range()), left);
        }
        if shows_right {
            let rect = area.with_min_x(area.right() - right);
            middle.max.x = rect.left() - GAP;
            theme::section(ui, rect, |ui| self.group_strip(ui));
            let line = Rect::from_x_y_ranges(middle.right()..=rect.left(), area.y_range());
            self.splitter(ui, Side::Right, line, right);
        }
        let mut center = middle;
        if shows_bottom {
            let rect = middle.with_min_y(middle.bottom() - bottom);
            center.max.y = rect.top() - GAP;
            theme::section(ui, rect, |ui| self.film_strip(ui));
            let line = Rect::from_x_y_ranges(middle.x_range(), center.bottom()..=rect.top());
            self.splitter(ui, Side::Bottom, line, bottom);
        }
        theme::section(ui, center, |ui| self.center(ui));
    }

    /// The space between two sections: drag to resize, double-click to reset.
    fn splitter(&mut self, ui: &mut Ui, side: Side, rect: Rect, size: f32) {
        let id = Id::unique(("splitter", side as u8));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let p = palette(ui.ctx());
        let active = response.hovered() || response.dragged();
        let grip = if side == Side::Bottom { vec2(36.0, 4.0) } else { vec2(4.0, 36.0) };
        let color = if active { p.accent } else { p.line };
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), grip), 2, color);

        let (value, usual, (low, high)) = match side {
            Side::Left => (&mut self.settings.left, LEFT, (170.0, 420.0)),
            Side::Right => (&mut self.settings.right, RIGHT, (112.0, 1100.0)),
            Side::Bottom => (&mut self.settings.bottom, BOTTOM, (112.0, 420.0)),
        };
        if response.drag_started() {
            // from the size it has now, which can be less than the set one
            ui.data_mut(|d| d.insert_temp(id, size));
        }
        if response.dragged() {
            let delta = response.drag_delta();
            let moved = match side {
                Side::Left => delta.x,
                Side::Right => -delta.x,
                Side::Bottom => -delta.y,
            };
            let size: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(size) + moved;
            ui.data_mut(|d| d.insert_temp(id, size));
            *value = size.clamp(low, high).round();
        }
        if response.double_clicked() {
            *value = usual;
        }
        let cursor = if side == Side::Bottom { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal };
        response.on_hover_cursor(cursor);
    }

    // ---- the middle

    fn center(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 9.0;
        self.header(ui);
        self.data_line(ui);
        if self.cull_page.data.is_open && !self.cull.selected.is_empty() {
            self.all_data(ui);
        }
        let full = ui.max_rect();
        let bar = self.bar_height(full.width());
        let top = ui.cursor().top();
        let stage = Rect::from_min_max(
            pos2(full.left(), top),
            pos2(full.right(), full.bottom() - if bar > 0.0 { bar + 9.0 } else { 0.0 }),
        );
        if self.cull.order.is_empty() {
            centered(ui, stage, |ui| {
                ui.label(RichText::new("No photos match the filters").font(theme::heavy(22.0)));
                ui.add_space(4.0);
                if Btn::new("Clear filters").show(ui).clicked() {
                    self.clear_filters();
                }
            });
        } else if self.cull_page.photo_view {
            let page = &mut self.cull_page;
            page.viewer.zoom = page.zoom;
            page.viewer.show(ui, stage, &self.cull, &mut self.loader, self.settings.magnify);
            page.zoom = page.viewer.zoom;
        } else {
            self.show_grid(ui, stage);
        }
        if bar > 0.0 {
            let bar = Rect::from_min_max(pos2(full.left(), full.bottom() - bar), full.max);
            self.bar(ui, bar);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let photo_view = self.cull_page.photo_view;
        let count_below = width < if photo_view { 640.0 } else { 700.0 };
        let long = width >= if photo_view { 690.0 } else { 890.0 };
        let height = if count_below { theme::CONTROL + 24.0 } else { theme::CONTROL };
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let row = rect.with_max_y(rect.top() + theme::CONTROL);
        let left = theme::area(ui, row, theme::row_layout(), |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            self.header_left(ui, long);
            ui.min_rect().right()
        });
        let right = theme::area(ui, row, theme::row_layout_right(), |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            self.header_right(ui);
            ui.min_rect().left()
        });

        let p = palette(ui.ctx());
        let (shown, all, chosen) = (self.cull.order.len(), self.cull.count(), self.cull.selected.len());
        let photos = if self.cull.filters.is_on() { format!("{shown} of {all} photos") } else { count(shown, "photo") };
        let photos = ui.painter().layout_no_wrap(photos, bold(14.0), p.text);
        let color = if chosen > 1 { p.accent } else { p.muted };
        let chosen = ui.painter().layout_no_wrap(format!("·  {chosen} selected"), bold(14.0), color);
        let size = photos.size().x + 7.0 + chosen.size().x;
        let (x, y) = if count_below {
            (rect.center().x - size / 2.0, rect.bottom() - 9.0)
        } else {
            // in the middle, unless the buttons at the left need the room
            let space = (left + 12.0, right - 12.0 - size);
            ((rect.center().x - size / 2.0).min(space.1).max(space.0), row.center().y)
        };
        let at = pos2(x, y - photos.size().y / 2.0);
        ui.painter().galley(at + vec2(photos.size().x + 7.0, 0.0), chosen, color);
        ui.painter().galley(at, photos, p.text);
    }

    fn header_left(&mut self, ui: &mut Ui, long: bool) {
        if !self.settings.show_filters {
            let on = self.cull.filters.is_on();
            let tip = self.settings.keys.tip("Show filters", Action::Filters);
            let button = theme::icon_button_with(ui, Icon::Filter, &tip, theme::CONTROL, on, false);
            if on {
                ui.painter().circle_filled(button.rect.right_top() + vec2(-7.0, 7.0), 3.5, theme::LAMP);
            }
            if button.clicked() {
                self.settings.show_filters = true;
            }
        }
        let keys = &self.settings.keys;
        let (grid, photo) = (keys.tip("Grid", Action::Grid), keys.tip("Photo", Action::PhotoOrGrid));
        let views = [(false, Label::Icon(Icon::Grid), &*grid), (true, Label::Icon(Icon::Photo), &*photo)];
        if let Some(photo_view) = theme::segment(ui, "view", self.cull_page.photo_view, &views, None) {
            self.set_photo_view(photo_view);
        }
        let (toggle, config) = theme::split(ui, |ui| {
            let text = if long { "Group photos" } else { "Group" };
            let tip = self.settings.keys.tip("Turn grouping on or off", Action::Grouping);
            let toggle = Btn::new(text).on(self.settings.grouping).tip(&tip).first().show(ui);
            (toggle, config_button(ui, self.pop == Some(Pop::Grouping), "Grouping settings"))
        });
        if toggle.clicked() {
            self.toggle_grouping();
        }
        self.popup(Pop::Grouping, &config, RectAlign::BOTTOM_START, 480.0, |app, ui| app.grouping_choices(ui));
        if self.cull_page.photo_view {
            return self.sources_button(ui, long);
        }
        let has_groups = self.cull.has_groups;
        theme::split(ui, |ui| {
            let s = &mut self.settings;
            for (on, enabled, icon, name) in [
                (&mut s.collapse_stacks, s.grouping, Icon::Stack, "Stacks"),
                (&mut s.collapse_groups, has_groups, Icon::Scene, "Groups"),
            ] {
                let is_on = *on && enabled;
                let what = name.to_lowercase();
                let tip = match (enabled, is_on) {
                    (false, _) => format!("Turn on grouping to collapse {what}"),
                    (true, true) => format!("Expand {what}: every photo gets its own space"),
                    (true, false) => format!("Collapse {what}: each takes one space"),
                };
                let button = Btn::new(if long { name } else { "" })
                    .icon(icon)
                    .icon_size(17.0)
                    .padding(12.0)
                    .on(is_on)
                    .muted(true)
                    .tip(&tip);
                let button = if name == "Stacks" { button.first() } else { button.second() };
                if ui.add_enabled_ui(enabled, |ui| button.show(ui)).inner.clicked() {
                    *on = !*on;
                }
            }
        });
        self.sources_button(ui, long);
    }

    /// With several cards or folders open: their clocks, and double photos.
    fn sources_button(&mut self, ui: &mut Ui, long: bool) {
        let many = self.places.len();
        if many < 2 {
            return;
        }
        let are_cards = self.places.iter().all(|p| p.kind == crate::places::Kind::Card);
        let (what, icon) = if are_cards { ("cards", Icon::Card) } else { ("folders", Icon::Folder) };
        let text = if long { format!("{many} {what}") } else { many.to_string() };
        let is_moved = self.clocks().iter().any(|c| *c != 0);
        let button = Btn::new(&text).icon(icon).icon_size(17.0).padding(12.0).on(self.pop == Some(Pop::Sources));
        let button = button.tip("Match the clocks of the cameras, and choose how photos on two cards show").show(ui);
        if is_moved {
            ui.painter().circle_filled(button.rect.right_top() + vec2(-6.0, 6.0), 3.5, theme::LAMP);
        }
        self.popup(Pop::Sources, &button, RectAlign::BOTTOM_START, 400.0, |app, ui| app.source_choices(ui));
    }

    /// From right to left.
    fn header_right(&mut self, ui: &mut Ui) {
        if self.cull_page.photo_view {
            if !self.settings.show_groups {
                let button = theme::icon_button_with(ui, Icon::Panel, "Show the groups", theme::CONTROL, false, true);
                if button.clicked() {
                    self.settings.show_groups = true;
                }
            }
            let scale = self.cull_page.zoom.map_or(self.settings.magnify, |z| z.scale);
            let text = format!("{:.0}%", scale * 100.0);
            let (config, toggle) = theme::split(ui, |ui| {
                ui.with_layout(theme::row_layout_right(), |ui| {
                    let config = config_button(ui, self.pop == Some(Pop::Magnify), "Magnify settings");
                    let tip = self.settings.keys.tip("Magnify on or off", Action::Magnify)
                        + ". Or hold the mouse button on the photo.";
                    let toggle = Btn::new(&text)
                        .icon(Icon::Magnify)
                        .icon_size(17.0)
                        .width(88.0)
                        .on(self.cull_page.zoom.is_some())
                        .tip(&tip)
                        .first()
                        .show(ui);
                    (config, toggle)
                })
                .inner
            });
            if toggle.clicked() {
                self.cull_page.toggle_zoom(&self.settings, None);
            }
            self.popup(Pop::Magnify, &config, RectAlign::BOTTOM_END, 160.0, |app, ui| app.magnify_choices(ui));
        } else {
            let thumb = &mut self.settings.grid_thumb;
            theme::thumb_slider(ui, thumb, 110.0..=480.0, 5.0, 110.0, "Thumbnail size");
            ui.add_space(3.0);
        }
        let sort = self.settings.sort;
        let name = Sort::ALL.iter().find(|(s, _)| *s == sort).map_or("", |(_, n)| n).to_lowercase();
        let on = sort != Sort::Time || self.pop == Some(Pop::Sort);
        let button = theme::icon_button_with(ui, Icon::Sort, &format!("Sort by: {name}"), theme::CONTROL, on, false);
        self.popup(Pop::Sort, &button, RectAlign::BOTTOM_END, 204.0, |app, ui| app.sort_choices(ui));
        let on = &mut self.settings.more.marking_bar;
        let tip = if *on { "Hide the marking bar" } else { "Show the marking bar" };
        let tip = self.settings.keys.tip(tip, Action::MarkingBar);
        if theme::icon_button_with(ui, Icon::Star, &tip, theme::CONTROL, *on, false).clicked() {
            *on = !*on;
        }
    }

    // ---- the marking bar

    fn bar_height(&self, width: f32) -> f32 {
        let rows = if width < BAR_IN_ONE_ROW { 2.0 } else { 1.0 };
        let has_problem = self.save_problems().0 > 0;
        if !self.settings.more.marking_bar {
            return if has_problem { 44.0 } else { 0.0 };
        }
        let problem = if has_problem { 40.0 } else { 0.0 };
        10.0 + rows * theme::CONTROL + (rows - 1.0) * 8.0 + problem
    }

    fn bar(&mut self, ui: &mut Ui, rect: Rect) {
        let p = palette(ui.ctx());
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, p.line));
        let mut top = rect.top() + 10.0;
        let (problems, why) = self.save_problems();
        if problems > 0 {
            let line = Rect::from_min_size(pos2(rect.left(), top - 2.0), vec2(rect.width(), 34.0));
            let text = format!("Marks of {} not saved: {}", count(problems, "photo"), why.unwrap_or_default());
            theme::area(ui, line, theme::row_layout_right(), |ui| {
                if Btn::new("Try again").small().show(ui).clicked() {
                    self.save_again();
                }
                ui.with_layout(theme::row_layout(), |ui| {
                    ui.add(egui::Label::new(RichText::new(&text).color(p.error)).truncate()).on_hover_text(&text);
                });
            });
            top += 40.0;
        }
        if !self.settings.more.marking_bar {
            return;
        }
        let row = |n: f32| {
            Rect::from_min_size(pos2(rect.left(), top + n * (theme::CONTROL + 8.0)), vec2(rect.width(), theme::CONTROL))
        };
        let one_row = rect.width() >= BAR_IN_ONE_ROW;
        let (marks, others) = if one_row { (row(0.0), row(0.0)) } else { (row(0.0), row(1.0)) };
        let short = marks.width() < MARKS_WIDTH;
        let width = if short { MARKS_WIDTH - SHORTER } else { MARKS_WIDTH };
        let middle = marks.shrink2(vec2((marks.width() - width).max(0.0) / 2.0, 0.0));
        ui.add_enabled_ui(!self.cull.targets().is_empty(), |ui| {
            theme::area(ui, middle, theme::row_layout(), |ui| self.mark_buttons(ui, short));
        });

        let long = rect.width() >= if one_row { 1045.0 } else { 520.0 };
        let left = theme::area(ui, others, theme::row_layout(), |ui| {
            let (toggle, config) = theme::split(ui, |ui| {
                let toggle = Btn::new(if long { "Next after marking" } else { "" })
                    .icon(Icon::Advance)
                    .icon_size(17.0)
                    .padding(12.0)
                    .on(self.settings.advance.on)
                    .tip(&self.settings.keys.tip("Go on after marking, on or off", Action::Advance))
                    .first()
                    .show(ui);
                let open = self.pop == Some(Pop::Advance);
                (toggle, config_button(ui, open, "Next after marking settings"))
            });
            if toggle.clicked() {
                self.toggle_advance();
            }
            self.popup(Pop::Advance, &config, RectAlign::TOP_START, 336.0, |app, ui| app.advance_choices(ui));
            ui.min_rect().right()
        });
        let from = if one_row { middle.right() } else { left } + 12.0;
        theme::area(ui, others.with_min_x(from), theme::row_layout_right(), |ui| self.keywords(ui));
    }

    fn mark_buttons(&mut self, ui: &mut Ui, short: bool) {
        let p = palette(ui.ctx());
        ui.spacing_mut().item_spacing.x = 7.0;
        // what is set on the photo in view, as long as it is selected
        let marks = self.cull.current.filter(|c| self.cull.selected.contains(c));
        let marks = marks.map(|c| self.cull.photos[c].marks.clone()).unwrap_or_default();
        let dark = egui::Color32::from_rgb(0x10, 0x21, 0x0f);
        for (flag, text, icon, color, on_color, action) in [
            (Flag::Keep, "Keep", Icon::Check, p.keep, dark, Action::Keep),
            (Flag::Reject, "Reject", Icon::Cross, p.reject, egui::Color32::WHITE, Action::Reject),
        ] {
            let look = if marks.flag == Some(flag) { Look::Set(color, on_color) } else { Look::Plain };
            let width = match flag {
                _ if short => 40.0,
                Flag::Keep => 85.0,
                Flag::Reject => 92.0,
            };
            let tip = self.settings.keys.tip(text, action);
            let button =
                Btn::new(if short { "" } else { text }).icon(icon).icon_color(color).look(look).width(width).tip(&tip);
            if button.show(ui).clicked() {
                self.mark(&Change::Flag(Some(flag)));
            }
            if flag == Flag::Keep {
                let tip = self.settings.keys.tip("Clear keep or reject", Action::Reset);
                let button = Btn::new("").icon(Icon::Reset).icon_size(15.0).muted(true).width(RESET).height(RESET);
                if button.tip(&tip).show(ui).clicked() {
                    self.mark(&Change::Flag(None));
                }
            }
        }
        theme::upright_line(ui);

        ui.spacing_mut().item_spacing.x = 0.0;
        let fade = if ui.is_enabled() { 1.0 } else { 0.4 };
        let start = ui.cursor().left();
        let pointed = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|at| ui.is_enabled() && (at.y - ui.max_rect().center().y).abs() < 18.0)
            .map(|at| (at.x - start) / 25.0)
            .filter(|n| (0.0..5.0).contains(n));
        for n in 1..=5u8 {
            let (rect, response) = ui.allocate_exact_size(vec2(25.0, theme::CONTROL), Sense::click());
            let at = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
            if marks.stars >= n {
                paint_star(ui.painter(), at, p.pick.gamma_multiply(fade));
            } else {
                let color = if pointed.is_some_and(|at| at as u8 + 1 >= n) { p.pick } else { p.muted };
                Icon::Star.paint_lines(ui.painter(), at, color.gamma_multiply(fade), 1.7);
            }
            theme::focus_ring(ui, &response, rect, 6);
            let name = facts::stars(n);
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, marks.stars == n, name.clone()));
            if response.clicked() {
                self.mark(&Change::Stars(if marks.stars == n { 0 } else { n }));
            }
            response.on_hover_text(self.settings.keys.tip(&name, Action::Stars(n)));
        }
        theme::upright_line(ui);

        for tag in Tag::ALL {
            let (space, response) = ui.allocate_exact_size(vec2(24.0, theme::CONTROL), Sense::click());
            let dot = Rect::from_center_size(space.center(), Vec2::splat(16.0));
            ui.painter().rect_filled(dot, 5, tag.color().gamma_multiply(fade));
            if marks.tag == Some(tag) {
                ui.painter().rect_stroke(dot.expand(2.0), 7, Stroke::new(2.0, p.text), egui::StrokeKind::Outside);
            }
            theme::focus_ring(ui, &response, dot.expand(3.0), 7);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, marks.tag == Some(tag), tag.name())
            });
            if response.clicked() {
                self.toggle_tag(tag);
            }
            response.on_hover_text(self.settings.keys.tip(tag.name(), Action::Color(tag)));
        }
    }

    /// The box to add a keyword, and the ones there are to its left.
    fn keywords(&mut self, ui: &mut Ui) {
        let targets = self.cull.targets();
        ui.add_enabled_ui(!targets.is_empty(), |ui| {
            let width = ui.available_width().min(170.0);
            let field =
                theme::icon_field(ui, Icon::Tag, &mut self.cull_page.keyword, "Add keyword", vec2(width, theme::FIELD));
            let mut add = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if field.has_focus() || field.lost_focus() {
                if let Some(word) = self.suggestions(&field) {
                    self.cull_page.keyword = word;
                    add = true;
                }
            }
            if add {
                let text = std::mem::take(&mut self.cull_page.keyword);
                self.add_keywords(&text);
            }
        });
        let mut words: Vec<String> = Vec::new();
        for i in &targets {
            for word in &self.cull.photos[*i].marks.keywords {
                if !words.contains(word) {
                    words.push(word.clone());
                }
            }
        }
        if words.is_empty() || ui.available_width() < 50.0 {
            return;
        }
        let mut remove = None;
        ScrollArea::horizontal()
            .id_salt("keywords")
            .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.with_layout(theme::row_layout(), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for word in words {
                        if keyword(ui, &word) {
                            remove = Some(word);
                        }
                    }
                });
            });
        if let Some(word) = remove {
            self.mark(&Change::RemoveKeyword(word));
        }
    }

    /// Keywords used in this folder that fit what is typed.
    fn suggestions(&self, field: &egui::Response) -> Option<String> {
        let typed = self.cull_page.keyword.trim().to_lowercase();
        if typed.is_empty() {
            return None;
        }
        let known = self.cull.values.get(&crate::filter::Attr::Keywords)?;
        let fitting: Vec<&String> = known
            .iter()
            .map(|(word, _)| word)
            .filter(|w| *w != "No keywords" && w.to_lowercase().contains(&typed) && w.to_lowercase() != typed)
            .take(6)
            .collect();
        if fitting.is_empty() {
            return None;
        }
        let mut picked = None;
        egui::Popup::from_response(field)
            .open(true)
            .align(RectAlign::TOP_START)
            .gap(4.0)
            .width(field.rect.width())
            .frame(theme::popup_frame(&field.ctx, 5))
            .show(|ui| {
                ui.spacing_mut().interact_size.y = 27.0;
                ui.spacing_mut().item_spacing.y = 1.0;
                for word in fitting {
                    let line = ui.add_sized([ui.available_width(), 27.0], egui::Button::selectable(false, word));
                    // the field loses the focus on the press, so don't wait for the click
                    if line.is_pointer_button_down_on() || line.clicked() {
                        picked = Some(word.clone());
                    }
                }
            });
        picked
    }

    // ---- the strips

    /// All groups, at the right.
    fn group_strip(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 6.0;
        let groups = self.cull.groups.len();
        let name = match (self.settings.grouping, self.cull.has_groups) {
            (false, _) => "Photos".to_owned(),
            (true, false) => "Stacks".to_owned(),
            (true, true) => count(groups, "group"),
        };
        ui.horizontal(|ui| {
            title(ui, name);
            ui.with_layout(theme::row_layout_right(), |ui| {
                let tip = "Hide this section";
                if theme::icon_button_with(ui, Icon::Panel, tip, theme::CONTROL, false, true).clicked() {
                    self.settings.show_groups = false;
                }
            });
        });
        let width = (ui.available_width() - 10.0).min(110.0);
        theme::thumb_slider(ui, &mut self.settings.strip_thumb, 60.0..=320.0, 4.0, width, "Thumbnail size");
        ui.add_space(3.0);

        let area = Rect::from_min_max(ui.cursor().min, ui.max_rect().max + vec2(6.0, 0.0));
        let room = area.width() - 18.0;
        let thumb = self.settings.strip_thumb.min(room);
        let columns = (((room + 10.0) / (thumb + 10.0)) as usize).max(1);
        let cell = vec2(thumb - 5.0, ((thumb - 5.0) / 1.5).round());
        let left = (room - (columns as f32 * (thumb + 10.0) - 10.0)) / 2.0 + 4.0;
        let row = cell.y + 19.0;
        let place = |i: usize| {
            let at = vec2(left + (i % columns) as f32 * (thumb + 10.0), 8.0 + (i / columns) as f32 * row);
            Rect::from_min_size(at.to_pos2(), cell)
        };

        let current = self.cull.current.and_then(|c| self.cull.groups.iter().position(|g| g.contains(&c)));
        let key = current.map(|c| (c, (area.width() * 4.0) as u32 ^ (thumb as u32) << 16 ^ area.height() as u32));
        let scroll_to = (key != self.cull_page.groups_shown).then_some(current).flatten();
        self.cull_page.groups_shown = key;

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        theme::show_scroll_bars(&mut child);
        ScrollArea::vertical().id_salt("groups").auto_shrink(false).show_viewport(&mut child, |ui, view| {
            let origin = ui.max_rect().min.to_vec2();
            let height = (8.0 + groups.div_ceil(columns) as f32 * row).max(area.height());
            let (_, back) = ui.allocate_exact_size(vec2(area.width() - 12.0, height), Sense::click());
            if let Some(i) = scroll_to {
                // into the middle half, so that the next groups are in sight
                let place = place(i).translate(origin);
                let around = place.expand2(vec2(0.0, view.height() / 4.0));
                if around.height() <= view.height() {
                    ui.scroll_to_rect(around, None);
                } else {
                    ui.scroll_to_rect(place, Some(Align::Center));
                }
            }
            let first = ((view.top() - 8.0) / row).floor().max(0.0) as usize * columns;
            let last = ((view.bottom() / row).ceil() as usize + 1) * columns;
            let mut go_to = None;
            for i in first.min(groups)..last.min(groups) {
                let rect = place(i).translate(origin);
                let response = ui.interact(rect, ui.scope_id().with(("group", i)), Sense::click());
                let mut cards = Cards {
                    cull: &self.cull,
                    loader: &mut self.loader,
                    painter: ui.painter(),
                    palette: palette(ui.ctx()),
                    in_grid: false,
                    held: self.jobs.held(),
                    gap: FILM_GAP,
                };
                cards.group(&self.cull.groups[i], rect);
                if response.clicked() {
                    go_to = Some(i);
                }
                let on_chip =
                    response.hover_pos().is_some_and(|at| cards::reviewed_chip(rect).expand(3.0).contains(at));
                response.on_hover_text_at_pointer(self.about_group(&self.cull.groups[i], on_chip));
            }
            match go_to {
                Some(i) => {
                    let photo = self.cull.entrance(&self.cull.groups[i]);
                    self.cull.go(photo);
                }
                None if back.clicked() => self.cull.deselect(true),
                None => {}
            }
        });
    }

    /// The name and numbers of a group, or only what its mark means.
    fn about_group(&self, group: &[usize], only_reviewed: bool) -> String {
        let photos = &self.cull.photos;
        let first = *group.iter().min().expect("groups are never empty");
        let last = *group.iter().max().expect("groups are never empty");
        let time = facts::clocks(&photos[first], &photos[last]);
        if group.len() == 1 {
            return format!("{}, {time}", photos[first].title());
        }
        let reviewed = match self.cull.count_marked(group) {
            0 => String::new(),
            n => format!("Reviewed: {n} of {} photos marked", group.len()),
        };
        if only_reviewed && !reviewed.is_empty() {
            return reviewed;
        }
        let is_stack = self.cull.is_one_stack(group);
        let name = if is_stack { self.cull.found_stack(group[0]).kind.name() } else { "Group" };
        let about = format!("{name}, {} photos, {} kept, {time}", group.len(), self.cull.tally(group).0);
        if reviewed.is_empty() { about } else { format!("{about}\n{reviewed}") }
    }

    /// The photos of the group in view, at the bottom.
    fn film_strip(&mut self, ui: &mut Ui) {
        let Some(current) = self.cull.current else { return };
        let p = palette(ui.ctx());
        let group = self.cull.group_of(current).to_vec();
        let stack = self.cull.stack_of(current).to_vec();
        let found = self.cull.found_stack(current).clone();
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            ui.spacing_mut().item_spacing.x = 7.0;
            let icon = |ui: &mut Ui, icon: Icon| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                icon.paint(ui.painter(), rect, p.muted);
            };
            if self.cull.has_groups && !self.cull.is_one_stack(&group) {
                icon(ui, Icon::Scene);
                title(ui, group.len().to_string()).on_hover_text(format!("Group, {} photos", group.len()));
                ui.add_space(5.0);
            }
            let kind = if stack.len() > 1 { found.kind } else { crate::group::Kind::Single };
            icon(ui, cards::kind_icon(kind));
            title(ui, kind.name());
            ui.add_space(5.0);
            let mut text = facts::why(&self.cull.photos, &found);
            if stack.len() > 1 {
                text = format!("{} photos   {text}", stack.len());
            } else {
                let photo = &self.cull.photos[current];
                text = format!("{}, {}", facts::date_name(facts::date(photo)), facts::time(photo));
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                let whole = group.len() > 1 && self.cull.is_selected_whole(&group);
                let what = if self.cull.has_groups { "group" } else { "stack" };
                let button = format!("{} {what}", if whole { "Deselect" } else { "Select" });
                let clicked =
                    ui.add_enabled_ui(group.len() > 1, |ui| Btn::new(&button).small().show(ui).clicked()).inner;
                if clicked && whole {
                    self.cull.deselect(true);
                } else if clicked {
                    self.cull.select_all_of(&group);
                }
                let more = &mut self.settings.more;
                let tip = "Fit all photos of the group, in several rows if there is room";
                if theme::icon_button_with(ui, Icon::Fit, tip, 28.0, more.film_fits, false).clicked() {
                    more.film_fits = !more.film_fits;
                }
                let width = (ui.available_width() - 150.0).min(100.0);
                if width >= 50.0 {
                    let (low, high) = FILM;
                    let slider =
                        theme::thumb_slider(ui, &mut more.film_thumb, low..=high, 4.0, width, "Thumbnail size");
                    if slider.changed() {
                        more.film_fits = false;
                    }
                }
                ui.with_layout(theme::row_layout(), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
                });
            });
        });

        // with groups off the one stack lies spread out
        let units: Vec<Unit> = if self.cull.has_groups {
            let firsts = group.iter().filter(|i| self.cull.stack_of(**i)[0] == **i);
            firsts
                .map(|i| self.cull.stack_of(*i).to_vec())
                .map(|photos| Unit { stack: photos.clone(), photos, is_group: false })
                .collect()
        } else {
            group.iter().map(|i| Unit { photos: vec![*i], stack: vec![*i], is_group: false }).collect()
        };
        self.film(ui, &units, current);
    }

    fn film(&mut self, ui: &mut Ui, units: &[Unit], current: usize) {
        let area = Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
        let has_marks = units.iter().any(Unit::is_stack);
        let size = (!self.settings.more.film_fits).then_some(self.settings.more.film_thumb);
        let film =
            Film::new(area.size(), size, units.len(), |i, height| cards::strip_width(&units[i], height, has_marks));

        // keeps the current photo in the middle
        let at = units.iter().position(|u| u.photos.contains(&current)).unwrap_or(0);
        let key = Some((current, (film.size.x * 7.0) as u32 ^ (film.size.y as u32) << 16 ^ area.width() as u32));
        let scroll_to = key != self.cull_page.strip_shown;
        self.cull_page.strip_shown = key;

        let one_row = film.rows == 1;
        let wheel =
            if one_row && ui.rect_contains_pointer(area) { ui.input(|i| i.smooth_scroll_delta().y) } else { 0.0 };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        theme::show_scroll_bars(&mut child);
        let scroll = if one_row { ScrollArea::horizontal() } else { ScrollArea::vertical() };
        scroll.id_salt(("film", one_row)).auto_shrink(false).show_viewport(&mut child, |ui, view| {
            let origin = ui.max_rect().min;
            let room = if one_row { vec2(area.width(), 0.0) } else { vec2(area.width() - BAR, area.height()) };
            let (_, back) = ui.allocate_exact_size(film.size.max(room), Sense::click());
            let place = |i: usize| film.places[i].translate(origin.to_vec2());
            if scroll_to {
                ui.scroll_to_rect(place(at), Some(Align::Center));
            }
            if wheel != 0.0 {
                ui.scroll_with_delta(vec2(wheel, 0.0));
            }
            let mut clicked = None;
            for (i, unit) in units.iter().enumerate() {
                if !view.expand(8.0).intersects(film.places[i]) {
                    continue;
                }
                let rect = place(i);
                let response = ui.interact(rect, ui.scope_id().with(("photo", i)), Sense::click());
                let on_marks = |at: egui::Pos2| unit.is_stack() && at.y < rect.top() + cards::MARK_ROW;
                let spot = response.hover_pos();
                let pointed = spot.filter(|at| !on_marks(*at)).map(|at| cards::photo_at(unit, rect, at));
                let marks_pointed = spot.is_some_and(on_marks);
                let mut cards = Cards {
                    cull: &self.cull,
                    loader: &mut self.loader,
                    painter: ui.painter(),
                    palette: palette(ui.ctx()),
                    in_grid: false,
                    held: self.jobs.held(),
                    gap: FILM_GAP,
                };
                // single photos stay in line with those of the stacks
                let top = if has_marks && !unit.is_stack() { rect.top() + cards::MARK_ROW } else { rect.top() };
                cards.unit(unit, rect.with_min_y(top), pointed, marks_pointed);
                if response.clicked() {
                    clicked = Some((i, pointed));
                }
                if let Some(photo) = pointed {
                    response.on_hover_text_at_pointer(self.cull.photos[photo].title());
                }
            }
            let modifiers = ui.input(|i| i.modifiers);
            match clicked {
                Some((_, Some(photo))) => self.cull.click(photo, modifiers.shift, modifiers.command),
                Some((i, None)) => self.cull.select_all_of(&units[i].stack),
                None if back.clicked() => self.cull.deselect(true),
                None => {}
            }
        });
    }
}

/// The least between two photos of the bottom strip.
pub const FILM_GAP: f32 = 9.0;
/// Room above and below all of its photos.
const FILM_EDGE: f32 = 4.0;
/// Photos don't get lower than this to fit into the strip, nor higher.
const FILM_LOW: f32 = 66.0;
const FILM_HIGH: f32 = 213.0;
/// Room for a scroll bar.
pub const BAR: f32 = 12.0;

/// Where everything in the bottom strip goes.
pub struct Film {
    pub places: Vec<Rect>,
    pub rows: usize,
    pub size: Vec2,
}

impl Film {
    /// Shows `count` things at the set size of a thumbnail, or as large as
    /// possible with all of them in sight. `width` tells how wide one is.
    pub fn new(room: Vec2, size: Option<f32>, count: usize, width: impl Fn(usize, f32) -> f32) -> Film {
        let inside = room - Vec2::splat(2.0 * FILM_EDGE);
        let height_of = |rows: usize| (inside.y - (rows - 1) as f32 * FILM_GAP) / rows as f32;
        let rows_of = |height: f32| (((inside.y + FILM_GAP) / (height + FILM_GAP)) as usize).max(1);
        // the first of each row, when they stand `height` high
        let divide = |height: f32, wide: f32| {
            let mut firsts = vec![0];
            let mut x = 0.0;
            for i in 0..count {
                let w = width(i, height);
                if x > 0.0 && x + w > wide + 0.01 {
                    firsts.push(i);
                    x = 0.0;
                }
                x += w + FILM_GAP;
            }
            firsts
        };
        let too_wide = |height: f32, wide: f32| (0..count).any(|i| width(i, height) > wide);

        let mut fitting: Option<f32> = None;
        if size.is_none() {
            for rows in 1.. {
                let highest = height_of(rows).min(FILM_HIGH);
                let fits = |height: f32| divide(height, inside.x).len() <= rows && !too_wide(height, inside.x);
                if highest < FILM_LOW.min(inside.y) || fitting.is_some_and(|best| best >= highest) {
                    break;
                }
                let mut low = FILM_LOW.min(highest);
                if !fits(low) {
                    continue;
                }
                let mut high = highest;
                if fits(high) {
                    low = high;
                }
                while high - low > 0.5 {
                    let middle = (low + high) / 2.0;
                    if fits(middle) { low = middle } else { high = middle }
                }
                fitting = Some(fitting.unwrap_or(0.0).max(low));
            }
        }
        let is_scrolled = fitting.is_none();
        let height = match (fitting, size) {
            (Some(height), _) => height,
            (None, Some(size)) => (size / 1.5).min(inside.y),
            (None, None) => height_of(rows_of(FILM_LOW)).min(FILM_HIGH),
        }
        .max(30.0);

        let wide = if is_scrolled { inside.x - BAR } else { inside.x };
        // one row goes on to the right, several go on below
        let one_row = is_scrolled && (rows_of(height) == 1 || too_wide(height, wide));
        let height = if one_row { height.min(inside.y - BAR).max(30.0) } else { height };
        let firsts = if one_row { vec![0] } else { divide(height, wide) };
        let mut places = Vec::with_capacity(count);
        let mut gap = FILM_GAP;
        let mut right: f32 = 0.0;
        for (row, first) in firsts.iter().enumerate() {
            let next = firsts.get(row + 1).copied();
            let widths: Vec<f32> = (*first..next.unwrap_or(count)).map(|i| width(i, height)).collect();
            let spare = wide - widths.iter().sum::<f32>();
            let gaps = widths.len().saturating_sub(1).max(1) as f32;
            // full rows reach both edges, the last one goes on with their gaps
            gap = match next {
                Some(_) => (spare / gaps).max(FILM_GAP),
                None if one_row => FILM_GAP,
                None => gap.min(spare / gaps).max(FILM_GAP),
            };
            let mut x = FILM_EDGE;
            let y = FILM_EDGE + row as f32 * (height + FILM_GAP);
            for width in widths {
                places.push(Rect::from_min_size(pos2(x, y), vec2(width, height)));
                right = right.max(x + width);
                x += width + gap;
            }
        }
        let rows = firsts.len();
        let bottom = FILM_EDGE + rows as f32 * (height + FILM_GAP) - FILM_GAP;
        // several rows, or few enough to see, need no more than there is
        let size = vec2(right + FILM_EDGE, bottom + FILM_EDGE);
        Film { places, rows: if one_row || (rows == 1 && is_scrolled) { 1 } else { rows.max(2) }, size }
    }
}

/// How wide the buttons in the middle of the marking bar are.
const MARKS_WIDTH: f32 = 85.0 + RESET + 92.0 + 7.0 * 3.0 + 13.0 + 7.0 + 125.0 + 13.0 + 7.0 * 24.0;
/// What it saves to show Keep and Reject as icons only.
const SHORTER: f32 = 85.0 + 92.0 - 2.0 * 40.0;
const BAR_IN_ONE_ROW: f32 = 925.0;
/// The small button between Keep and Reject.
const RESET: f32 = 28.0;

pub fn config_button(ui: &mut Ui, open: bool, tip: &str) -> egui::Response {
    let button = Btn::new("").icon(Icon::Settings).icon_size(17.0).padding(10.0).muted(true);
    button.on(open).tip(tip).second().show(ui)
}

/// A keyword on the photos. A click takes it away.
fn keyword(ui: &mut Ui, word: &str) -> bool {
    let p = palette(ui.ctx());
    let text = theme::layout_text(ui, word, bold(13.0));
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 32.0, 25.0), Sense::click());
    ui.painter().rect_filled(rect, 7, if response.hovered() { p.raised } else { p.line });
    ui.painter().galley(rect.left_center() + vec2(8.0, -text.size().y / 2.0), text, p.text);
    let cross = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), Vec2::splat(11.0));
    Icon::Cross.paint_lines(ui.painter(), cross, p.text, 3.0);
    theme::focus_ring(ui, &response, rect, 7);
    response.on_hover_text("Remove").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(room: Vec2, size: Option<f32>, count: usize) -> Film {
        let film = Film::new(room, size, count, |_, height| height * 1.5);
        assert_eq!(film.places.len(), count);
        film
    }

    #[test]
    fn strips_fit_their_photos_as_large_as_possible() {
        let room = vec2(1000.0, 150.0);
        let few = film(room, None, 3);
        assert!(few.places[0].height() > 141.0, "the whole height");
        assert!(few.places.iter().all(|p| p.top() == few.places[0].top()));

        let more = film(room, None, 8);
        assert!(more.size.x <= 1000.5 && more.size.y <= 150.5, "{:?}", more.size);
        // two rows only pay off when they are high enough
        assert_eq!(more.places[7].top(), more.places[0].top());

        let tall = film(vec2(1000.0, 400.0), None, 12);
        assert!(tall.rows > 1 && tall.size.y <= 400.5);
        let last_of_first = tall.places.iter().take_while(|p| p.top() == tall.places[0].top()).last().unwrap();
        assert!((last_of_first.right() - 996.0).abs() < 1.0, "reaches the edge");

        let many = film(room, None, 200);
        assert!(many.places[0].height() >= 60.0 && many.size.y > 150.0, "scrolls");
        let many = film(vec2(1000.0, 400.0), None, 500);
        assert!(many.rows > 1 && many.size.y > 400.0 && many.size.x <= 1000.0);
    }

    #[test]
    fn strips_keep_a_set_size() {
        let small = film(vec2(1000.0, 300.0), Some(96.0), 40);
        assert_eq!(small.places[0].height(), 64.0);
        assert!(small.rows > 1);
        // never higher than the strip
        assert!(film(vec2(1000.0, 150.0), Some(320.0), 4).places[0].height() <= 142.0);
        assert_eq!(film(vec2(1000.0, 150.0), Some(320.0), 40).rows, 1);
        film(vec2(200.0, 60.0), None, 2);
    }
}
