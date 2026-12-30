//! The home page: cards and folders to open, a look at what they hold, and
//! where the photos go from here.

use egui::{Align, Color32, Id, Key, Layout, Rect, RectAlign, Response, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::app::{App, Folder, Pop};
use crate::cards;
use crate::copies::Tally;
use crate::copied::{AboutCopies, copied_words};
use crate::exif::date_from_days;
use crate::facts::{self, count};
use crate::filter::{Attr, counts};
use crate::icons::Icon;
use crate::loader::Size;
use crate::more::Visit;
use crate::photo::{self, Photo};
use crate::places::{self, Drive, Kind};
use crate::settings::Summary;
use crate::system;
use crate::tasks::Op;
use crate::theme::{self, Btn, DARK_TEXT, LAMP, Look, bold, heavy, palette, regular};
use crate::timeline::{self, Mark, Widths};

#[derive(Default)]
pub struct Home {
    /// Which photo the timeline shows, counted among those there are.
    at: usize,
    /// Marks on the timeline while the folder is read.
    early_marks: Vec<Mark>,
    pub about: AboutCopies,
}

const REEL: f32 = 42.0;
/// Lines of each list in the summary.
const LIST: usize = 4;
/// Folders under "Recent".
const RECENT: usize = 5;
/// Where the three parts of the page stand beside each other.
const WIDE: f32 = 1036.0;

impl App {
    pub fn show_home(&mut self, ui: &mut Ui, area: Rect, frame: &eframe::Frame) {
        let wide = area.width() >= WIDE;
        // heights are known from the last time it was drawn
        let id = Id::unique("home heights");
        let old: [f32; 3] = ui.data(|d| d.get_temp(id)).unwrap_or([200.0, area.height(), area.height()]);
        let mut new = old;
        theme::area(ui, area, Layout::top_down(Align::Min), |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let origin = ui.max_rect().min;
                let mut place = |ui: &mut Ui, app: &mut App, part: usize, at: egui::Pos2, width: f32| {
                    let rect = Rect::from_min_size(at, vec2(width, old[part]));
                    new[part] = match part {
                        0 => app.intro(ui, rect, if wide { 60.0 } else { 40.0 }),
                        1 => card(ui, rect, vec2(20.0, 16.0), |ui| app.sources_card(ui, frame)),
                        _ => card(ui, rect, vec2(20.0, 16.0), |ui| app.look_card(ui)),
                    };
                };
                if wide {
                    let room = area.width() - 8.0;
                    let gap = (room * 0.028).clamp(18.0, 38.0);
                    let intro = 230.0;
                    let folders = (room * 0.284).clamp(330.0, 410.0);
                    let look = (room - intro - folders - 2.0 * gap).clamp(430.0, 602.0);
                    let mut left = origin.x + ((room - intro - folders - look - 2.0 * gap) / 2.0).max(0.0);
                    for (part, width) in [intro, folders, look].into_iter().enumerate() {
                        let top = origin.y + ((area.height() - old[part]) / 2.0).max(0.0);
                        place(ui, self, part, pos2(left, top), width);
                        left += width + gap;
                    }
                } else {
                    let width = (area.width() * 0.94).min(640.0);
                    let left = origin.x + (area.width() - width) / 2.0;
                    let mut top = origin.y + 4.0;
                    for (part, height) in old.iter().enumerate() {
                        place(ui, self, part, pos2(left, top), width);
                        top += height + 18.0;
                    }
                }
            });
        });
        self.copies_popup(ui.ctx());
        if new.iter().zip(&old).any(|(a, b)| (a - b).abs() > 0.5) {
            ui.data_mut(|d| d.insert_temp(id, new));
            ui.request_repaint();
        }
    }

    /// Returns its height, as the cards do.
    fn intro(&mut self, ui: &mut Ui, rect: Rect, size: f32) -> f32 {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(RichText::new("NIPP").font(heavy(size)).line_height(Some(size * 1.05)));
        ui.add_space(size * 0.14);
        ui.label(RichText::new("Nvertd Image Pre-Processing").font(regular(17.0)));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().interact_size.y = 20.0;
            for (text, strong) in [("Made by", false), ("Nvertd", true), ("with", false), ("Claude", true)] {
                let text = RichText::new(text).font(if strong { bold(15.0) } else { regular(15.0) });
                ui.label(if strong { text } else { text.weak() });
            }
        });
        ui.add_space(6.0);
        self.version_button(ui, true);
        child.min_rect().height()
    }

    // ---- cards and folders

    fn sources_card(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.label(RichText::new("Cards and drives").font(bold(16.0)));
        let drives = self.watcher.drives();
        ui.spacing_mut().item_spacing.y = 6.0;
        if drives.is_empty() {
            let text = if self.watcher.has_looked() { "No card or drive is plugged in" } else { "Looking ..." };
            ui.weak(text);
        }
        for drive in &drives {
            let is_open = self.places.iter().any(|p| p.path == drive.folder) && self.folder != Folder::None;
            let tally = drive.photos.as_ref().filter(|p| !p.is_empty()).map(|_| self.tally_of(Some(drive)));
            let (picked, copied) = drive_row(ui, drive, is_open, tally.as_deref());
            if let Some(copied) = copied {
                self.home.about.touch(Some(drive.folder.clone()), &copied);
            }
            match picked {
                Some(Pick::Only) => self.open_folders(vec![drive.folder.clone()]),
                Some(Pick::Flip) => {
                    let mut paths = self.open_paths();
                    if is_open {
                        paths.retain(|p| *p != drive.folder);
                    } else {
                        paths.push(drive.folder.clone());
                    }
                    self.open_folders(paths);
                }
                None => {}
            }
        }

        ui.spacing_mut().item_spacing.y = 9.0;
        ui.add_space(8.0);
        ui.label(RichText::new("Or pick a folder").font(bold(16.0)));
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        let badges = places::badges(&self.open_paths());
        let mut line = 0;
        while line < self.lines.len() {
            // it can close itself
            self.folder_line(ui, line, badges.get(line), frame);
            line += 1;
        }
        let open = self.open_paths().len();
        ui.horizontal(|ui| {
            let add = if open == 0 {
                Btn::new("Choose folder").icon(Icon::Folder)
            } else {
                Btn::new("Add folder").icon(Icon::Plus).tip("Open another folder together with this")
            };
            if add.icon_size(16.0).show(ui).clicked() {
                self.browse(Some(open), frame, ui.ctx());
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                let mut on = self.settings.subfolders;
                if theme::switch(ui, &mut on, "Subfolders") {
                    self.settings.subfolders = on;
                    if open > 0 {
                        self.open_folders(self.open_paths());
                    }
                }
            });
        });
        self.recent(ui);
    }

    /// The path of an open folder, to change or close it.
    fn folder_line(&mut self, ui: &mut Ui, line: usize, badge: Option<&String>, frame: &eframe::Frame) {
        let p = palette(ui.ctx());
        let size = vec2(ui.available_width(), theme::FIELD);
        let is_open = badge.is_some();
        let (left, right) = if is_open { (33, 66) } else { (11, 11) };
        let hint = "Type a folder, or choose one";
        let text = &mut self.lines[line];
        let field = theme::wide_field(ui, text, hint, size, left, right);
        let text = text.trim().trim_matches('"').to_owned();
        let is_typed = self.places.get(line).is_none_or(|p| p.path.display().to_string() != text);
        if field.lost_focus() && !text.is_empty() && is_typed {
            self.set_folder(line, text.into());
        } else if field.changed() {
            self.bad_line = None;
        }
        if let Some(badge) = badge {
            let at = Rect::from_center_size(field.rect.left_center() + vec2(18.0, 0.0), Vec2::splat(17.0));
            paint_badge(ui.painter(), at, badge, places::color(line));
            let icons = Rect::from_min_max(field.rect.right_top() - vec2(64.0, 0.0), field.rect.max - vec2(4.0, 0.0));
            theme::area(ui, icons, theme::row_layout_right(), |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                let button = |ui: &mut Ui, icon, tip| {
                    let button = theme::icon_button_with(ui, icon, tip, 28.0, false, false);
                    button.on_hover_cursor(egui::CursorIcon::Default).clicked()
                };
                if button(ui, Icon::Cross, "Close this folder") {
                    self.close_folder(line);
                }
                if button(ui, Icon::Folder, "Change this folder") {
                    self.browse(Some(line), frame, ui.ctx());
                }
            });
        }
        if self.bad_line == Some(line) {
            ui.label(RichText::new("That folder does not exist").font(regular(13.0)).color(p.error));
        }
    }

    fn recent(&mut self, ui: &mut Ui) {
        let visits: Vec<Visit> = self.settings.more.visits.iter().take(RECENT).cloned().collect();
        if visits.is_empty() {
            return;
        }
        ui.add_space(3.0);
        theme::separator(ui);
        ui.add_space(3.0);
        ui.label(RichText::new("Recent").font(bold(16.0)));
        let paths: Vec<Vec<_>> =
            visits.iter().map(|v| v.spots.iter().map(|s| self.watcher.find(&s.id, &s.path)).collect()).collect();
        let here = self.watcher.are_here(&paths.concat());
        let mut here = here.into_iter();
        let now = system::now();
        ui.spacing_mut().item_spacing.y = 2.0;
        for (visit, paths) in visits.iter().zip(&paths) {
            // looks at every one, to stay in step
            let is_here = here.by_ref().take(paths.len()).filter(|h| *h).count() == paths.len();
            // another card can have the letter now
            let is_same = visit.spots.iter().zip(paths).all(|(s, path)| self.watcher.id_of(path) == s.id);
            let paths = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" + ");
            if visit_row(ui, visit, &paths, is_here && is_same, now) {
                self.open_visit(visit);
            }
        }
    }

    // ---- what is known about the photos

    fn look_card(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 9.0;
        // it takes its place at once, so that nothing moves while it fills
        if self.folder == Folder::Scanning || (self.folder == Folder::Open && !self.cull.is_empty()) {
            self.summary(ui);
            self.look_inside(ui);
        } else {
            self.about_folders(ui);
        }
        ui.add_space(1.0);
        self.where_to(ui);
    }

    /// How far reading is, or what was found; and whether filters are on.
    fn about_folders(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let photos = self.cull.count();
        let filtered = (self.folder == Folder::Open && photos > 0 && self.cull.filters.is_on())
            .then(|| format!("Filters show {} of {}", self.cull.order.len(), count(photos, "photo")));
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 26.0;
            ui.with_layout(theme::row_layout_right(), |ui| {
                if let Some(text) = filtered
                    && filter_chip(ui, &text)
                {
                    self.clear_filters();
                }
                ui.with_layout(theme::row_layout(), |ui| {
                    let text = self.folders_text();
                    let galley =
                        theme::fit_text(ui.painter(), &text, regular(13.5), p.muted, ui.available_width() - 4.0);
                    ui.label(galley).on_hover_text(text);
                });
            });
        });
    }

    fn folders_text(&self) -> String {
        let skipped = match self.skipped {
            0 => String::new(),
            n => format!(". {} of other kinds can't be opened yet", count(n, "photo")),
        };
        match self.folder {
            Folder::None => "Tick a card, choose a folder, or drop one here".to_owned(),
            Folder::Scanning => match self.scan_progress() {
                Some((read, found)) if found > 0 => format!("Reading {read} of {found} photos ..."),
                _ => "Looking for photos ...".to_owned(),
            },
            Folder::Open if !self.cull.is_empty() => {
                let mut folders: Vec<_> = self.cull.live().map(|i| self.cull.photos[i].folder()).collect();
                folders.sort();
                folders.dedup();
                let cards = self.places.iter().filter(|p| p.kind == Kind::Card).count();
                let cards = if cards > 1 { format!(", {cards} cards") } else { String::new() };
                let twins = match self.cull.count_twins() {
                    n if n > 0 && self.settings.more.twins_once => {
                        format!(", {} on both shown once", count(n, "photo"))
                    }
                    _ => String::new(),
                };
                format!("{}{cards}{twins}{skipped}", count(folders.len(), "folder"))
            }
            Folder::Open if self.settings.subfolders => format!("No photos NIPP can open in this folder{skipped}"),
            Folder::Open => format!("No photos NIPP can open here. Subfolders is off{skipped}"),
        }
    }

    fn summary(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let shows = |s| self.settings.summary.contains(&s);
        // while the folder is read: what is known so far
        let early = self.scan.iter().flat_map(|scan| scan.photos.iter().flatten());
        let live = || early.clone().chain(self.cull.live().map(|i| &self.cull.photos[i]));
        let bytes: u64 = live().map(|p| p.bytes).sum();
        let of = |attr| {
            let mut list = match &self.scan {
                Some(_) => counts(attr, live(), &[]),
                None => self.cull.values.get(&attr).cloned().unwrap_or_default(),
            };
            list.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            list
        };
        let photos = self.scan.as_ref().map_or(self.cull.count(), |scan| scan.photos.len());

        // every number has room for the longest it can get, so nothing moves
        // while they grow
        let digits = "8".repeat(photos.to_string().len().max(2));
        let mut button = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let most = theme::layout_text(ui, format!("{digits} photos   888.8 GB"), heavy(18.0)).size();
            let (rect, _) = ui.allocate_exact_size(vec2(most.x + 27.0, 36.0), Sense::hover());
            ui.painter().rect_stroke(rect, 10, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            if photos > 0 {
                let text =
                    theme::layout_text(ui, format!("{}   {}", count(photos, "photo"), facts::size(bytes)), heavy(18.0));
                ui.painter().galley(rect.center() - text.size() / 2.0, text, p.text);
            }
            if shows(Summary::Span) {
                let first = live().min_by(|a, b| a.time.total_cmp(&b.time));
                let last = live().max_by(|a, b| a.time.total_cmp(&b.time));
                ui.add_space((ui.available_width() * 0.09).clamp(14.0, 36.0));
                let span = first.zip(last).map(|(first, last)| time_span(first, last));
                paint_span(ui, span);
            }
            if shows(Summary::Orientation) {
                ui.add_space((ui.available_width() * 0.1).clamp(12.0, 34.0));
                let orientations = of(Attr::Orientation);
                for (name, icon) in [("Horizontal", Icon::Horizontal), ("Vertical", Icon::Vertical)] {
                    let n = orientations.iter().find(|(v, _)| v == name).map_or(0, |(_, n)| *n);
                    if n == 0 {
                        continue;
                    }
                    let text = theme::layout_text(ui, n.to_string(), regular(14.0));
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(23.0 + text.size().x + 14.0, 20.0), Sense::hover());
                    let at = Rect::from_min_size(rect.left_top() + vec2(0.0, 1.0), Vec2::splat(18.0));
                    icon.paint(ui.painter(), at, p.muted);
                    ui.painter().galley(pos2(rect.left() + 23.0, rect.center().y - text.size().y / 2.0), text, p.muted);
                    response.on_hover_text(format!("{n} {}", name.to_lowercase()));
                }
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                let open = self.pop == Some(Pop::Summary);
                let tip = "Choose what the summary shows";
                button = Some(theme::icon_button_with(ui, Icon::Dots, tip, 30.0, open, false));
            });
        });
        let lists: Vec<(&str, Option<Icon>, Vec<(String, usize)>)> = [
            (Summary::Formats, "Formats", None, Attr::Format),
            (Summary::Cameras, "Cameras", Some(Icon::Camera), Attr::Camera),
            (Summary::Lenses, "Lenses", Some(Icon::Lens), Attr::Lens),
        ]
        .into_iter()
        .filter(|(summary, ..)| shows(*summary))
        .map(|(_, name, icon, attr)| (name, icon, of(attr)))
        .collect();

        self.about_folders(ui);
        if !lists.is_empty() {
            summary_lists(ui, &lists);
        }
        if let Some(button) = button {
            self.popup(Pop::Summary, &button, RectAlign::BOTTOM_END, 230.0, |app, ui| app.summary_choices(ui));
        }
    }

    fn look_inside(&mut self, ui: &mut Ui) {
        // the line fills up while the photos are read
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::PROGRESS), Sense::hover());
        let p = palette(ui.ctx());
        match self.scan_progress() {
            Some((read, found)) if found > 0 => {
                let done = line.with_max_x(line.left() + line.width() * read as f32 / found as f32);
                ui.painter().rect_filled(line, 3, p.line);
                ui.painter().rect_filled(done, 3, p.pick);
            }
            _ => _ = ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, p.line)),
        }

        // a place for every photo; while the folder is read, some are empty
        let photos: Vec<Option<(usize, &Photo)>> = match &self.scan {
            Some(scan) => scan.photos.iter().enumerate().map(|(i, p)| Some((i, p.as_ref()?))).collect(),
            None => self.cull.live().map(|i| Some((i, &self.cull.photos[i]))).collect(),
        };
        let count = photos.len();
        let (loader, home) = (&mut self.loader, &mut self.home);
        home.at = home.at.min(count.saturating_sub(1));
        let width = ui.available_width();
        // as large as fits, so that the page doesn't need to scroll
        let screen = ui.ctx().content_rect().height();
        let peek_height = (screen - 640.0).clamp(130.0, 256.0).round();
        ui.spacing_mut().item_spacing.y = 7.0;
        let (peek, _) = ui.allocate_exact_size(vec2(width, peek_height + 36.0), Sense::hover());
        let (reel, response) = ui.allocate_exact_size(vec2(width, REEL), Sense::click_and_drag());
        let (ticks, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());

        if let Some(at) = response.hover_pos().or(response.interact_pointer_pos()) {
            let part = ((at.x - reel.left()) / width).clamp(0.0, 0.9999);
            home.at = (part * count as f32) as usize;
        }
        if response.has_focus() {
            ui.memory_mut(|m| {
                let filter = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
                m.set_focus_lock_filter(response.id, filter);
            });
            let step = ui.input(|i| {
                let n = |key| i.num_presses(key) as isize;
                n(Key::ArrowRight) + n(Key::ArrowUp) - n(Key::ArrowLeft) - n(Key::ArrowDown)
                    + 10 * (n(Key::PageUp) - n(Key::PageDown))
            });
            home.at = home.at.saturating_add_signed(step).min(count.saturating_sub(1));
        }
        theme::focus_ring(ui, &response, reel, 8);
        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);

        // the timeline, at its full width from the start
        ui.painter().rect_filled(reel, 8, p.stage);
        if count == 0 {
            return;
        }
        let tiles = ((width / 50.0).round() as usize).clamp(6.min(count), count);
        for i in 0..tiles {
            let range = i * count / tiles..((i + 1) * count / tiles).max(i * count / tiles + 1);
            let Some((id, photo)) = nearest(&photos, (2 * i + 1) * count / (2 * tiles), range) else { continue };
            let part = |i: usize| reel.left() + width * i as f32 / tiles as f32;
            let tile = Rect::from_x_y_ranges(part(i)..=part(i + 1), reel.y_range());
            loader.want(id, photo, Size::Small, 5);
            let round = |on: bool| if on { 8 } else { 0 };
            let corners = egui::CornerRadius {
                nw: round(i == 0),
                sw: round(i == 0),
                ne: round(i + 1 == tiles),
                se: round(i + 1 == tiles),
            };
            cards::paint_cover(ui.painter(), loader, id, photo, tile, corners);
        }

        paint_times(ui, ticks, &photos, &mut home.early_marks, self.scan.is_some());

        // the photo at the cursor, or the nearest there is
        let Some((id, photo)) = nearest(&photos, home.at, 0..count) else { return };
        let x = reel.left() + (home.at as f32 + 0.5) / count as f32 * width;
        let head = Rect::from_center_size(pos2(x, reel.center().y), vec2(3.0, REEL + 10.0));
        ui.painter().rect_filled(head.expand(1.0), 2, egui::Color32::from_black_alpha(0x60));
        ui.painter().rect_filled(head, 2, p.pick);
        let size = vec2(peek_height * 1.5, peek_height);
        let left = (x - size.x / 2.0).clamp(peek.left(), (peek.right() - size.x).max(peek.left()));
        let frame = Rect::from_min_size(pos2(left, peek.top()), size);
        ui.painter().rect_filled(frame, 9, p.stage);
        loader.want(id, photo, Size::Screen, 0);
        cards::paint_large(ui.painter(), loader, id, photo, frame, 9);
        let center = |y: f32| pos2(frame.center().x, frame.bottom() + y);
        ui.painter().text(center(12.0), egui::Align2::CENTER_CENTER, photo.title(), bold(14.0), p.text);
        let when = format!("{}, {}", facts::date_name(facts::date(photo)), facts::time(photo));
        ui.painter().text(center(28.0), egui::Align2::CENTER_CENTER, when, regular(12.5), p.muted);

        if self.scan.is_some() {
            return; // photos can still move when the times of all are known
        }
        // the next photos to either side, so that scrubbing shows them at once
        for next in [home.at + 1, home.at.wrapping_sub(1), home.at + 2, home.at.wrapping_sub(2)] {
            if let Some(Some((id, photo))) = photos.get(next) {
                loader.want(*id, photo, Size::Screen, 3);
            }
        }
    }

    // ---- where to go

    fn where_to(&mut self, ui: &mut Ui) {
        theme::separator(ui);
        let ready = self.folder == Folder::Open && !self.cull.is_empty();
        if ready {
            self.copied_line(ui);
        }
        let photos = self.cull.count();
        let text = if ready { format!("Open {}", count(photos, "photo")) } else { "Open".to_owned() };
        ui.add_enabled_ui(ready, |ui| {
            let button = Btn::new(&text).look(Look::Primary).height(42.0).width(ui.available_width());
            if button.show(ui).clicked() {
                self.to_photos();
            }
        });
        let text = if ready { format!("Or send all {photos} to") } else { "Or send all to".to_owned() };
        ui.label(RichText::new(text).font(regular(13.5)).weak());
        let width = (ui.available_width() - 16.0) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let all = |app: &App| app.cull.live().collect();
            let has_raw = ready && self.cull.live().any(|i| self.cull.photos[i].is_raw());
            if tool(ui, width, Icon::Swap, "UV/IR Convert", "Swap color channels, RAW only", has_raw) {
                self.send_to(Op::Convert, all(self));
            }
            if tool(ui, width, Icon::Files, "File Operations", "Rename, copy, move or delete", ready) {
                self.open_file_operations();
            }
            if tool(ui, width, Icon::Export, "Export", "To another file format", ready) {
                self.send_to(Op::Export, all(self));
            }
        });
    }
}

/// A frame with content as high as it needs. Returns its height.
fn card(ui: &mut Ui, rect: Rect, margin: Vec2, content: impl FnOnce(&mut Ui)) -> f32 {
    let p = palette(ui.ctx());
    ui.painter().rect(rect, 18, p.surface, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let inner = Rect::from_min_max(rect.min + margin, rect.max - margin);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
    child.spacing_mut().item_spacing.y = 9.0;
    content(&mut child);
    let height = child.min_rect().height() + 2.0 * margin.y;
    ui.allocate_rect(Rect::from_min_size(rect.min, vec2(rect.width(), height)), Sense::hover());
    height
}

/// The letter or number that stands for a folder.
pub fn paint_badge(painter: &egui::Painter, rect: Rect, badge: &str, color: Color32) {
    painter.rect_filled(rect, 5, color);
    let font = bold((rect.height() * 0.66).round());
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, badge, font, Color32::WHITE);
}

enum Pick {
    /// Opens this one alone.
    Only,
    /// Adds it to the others, or takes it away.
    Flip,
}

/// Returns what was picked, and the words about copies.
fn drive_row(ui: &mut Ui, drive: &Drive, is_open: bool, tally: Option<&Tally>) -> (Option<Pick>, Option<Response>) {
    let p = palette(ui.ctx());
    let is_empty = drive.photos.as_ref().is_some_and(|p| p.is_empty());
    let sense = if is_empty { Sense::hover() } else { Sense::click() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 57.0), sense);
    let id = response.id.with("tick");
    let title = drive.title();
    let mut painter = ui.painter().clone();
    if is_empty {
        painter.set_opacity(0.6);
    }
    let fill = match (is_open, response.hovered() && !is_empty) {
        (true, _) => p.text.gamma_multiply(0.07),
        (false, true) => p.raised,
        _ => Color32::TRANSPARENT,
    };
    let line = Stroke::new(1.0, if is_open { p.text } else { p.line });
    painter.rect(rect, 12, fill, line, egui::StrokeKind::Inside);
    let mut picked = response.clicked().then_some(Pick::Only);
    if !is_empty {
        let center = rect.left_center() + vec2(20.0, 0.0);
        theme::paint_tick(&painter, center, Some(is_open));
        let area = Rect::from_center_size(center, vec2(34.0, rect.height()));
        let tick = ui.interact(area, id, Sense::click());
        theme::focus_ring(ui, &tick, Rect::from_center_size(center, Vec2::splat(18.0)), 5);
        tick.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, is_open, format!("Open {title} too"))
        });
        if tick.on_hover_text("Open together with the others").clicked() {
            picked = Some(Pick::Flip);
        }
    }
    let at = Rect::from_center_size(rect.left_center() + vec2(51.0, 0.0), Vec2::splat(24.0));
    drive.kind.icon().paint_lines(&painter, at, p.pick, 1.7);
    let photos = match drive.photos.as_ref().map(|p| p.len()) {
        None => "Counting photos ...".to_owned(),
        Some(0) => "No photos".to_owned(),
        Some(n) => count(n, "photo"),
    };
    let free = drive.free.map(|free| format!(", {} free", facts::size(free))).unwrap_or_default();
    let copied = tally.map(|tally| {
        let (text, color, is_done) = match copied_words(tally) {
            (text, true) if tally.checked == tally.all => (text, p.keep, true),
            (text, true) => (text, LAMP, true),
            _ if tally.copied == 0 => ("Nothing copied".to_owned(), p.muted, false),
            (text, _) => (text, LAMP, false),
        };
        let text = painter.layout_no_wrap(text, bold(12.0), color);
        let size = vec2(text.size().x + if is_done { 17.0 } else { 0.0 }, 20.0);
        let at = Rect::from_min_size(rect.right_center() - vec2(11.0 + size.x, size.y / 2.0), size);
        if is_done {
            let icon = Rect::from_center_size(at.left_center() + vec2(6.5, 0.0), Vec2::splat(13.0));
            Icon::Check.paint_lines(&painter, icon, color, 3.0);
        }
        painter.galley(pos2(at.right() - text.size().x, at.center().y - text.size().y / 2.0), text, color);
        let words = ui.interact(at.expand2(vec2(4.0, 6.0)), id.with("copied"), Sense::click());
        theme::focus_ring(ui, &words, at.expand(3.0), 5);
        words.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Where the copies are"));
        words
    });
    let right = copied.as_ref().map_or(rect.right() - 11.0, |c| c.rect.left() - 4.0);
    two_lines(&painter, rect.with_min_x(rect.left() + 73.0).with_max_x(right), &title, &(photos + &free));
    theme::focus_ring(ui, &response, rect, 12);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, !is_empty, is_open, title.clone()));
    (picked, copied)
}

/// A bold line and a quieter one below it.
fn two_lines(painter: &egui::Painter, rect: Rect, first: &str, second: &str) {
    let p = palette(painter.ctx());
    let first = theme::fit_text(painter, first, bold(14.0), p.text, rect.width());
    let second = theme::fit_text(painter, second, regular(12.5), p.muted, rect.width());
    let top = rect.center().y - (first.size().y + 2.0 + second.size().y) / 2.0;
    painter.galley(pos2(rect.left(), top + first.size().y + 2.0), second, p.muted);
    painter.galley(pos2(rect.left(), top), first, p.text);
}

/// How long ago something was, in days of the calendar.
fn when(then: i64, now: i64) -> String {
    let (day, today) = (then.div_euclid(86400), now.div_euclid(86400));
    let date = date_from_days(day);
    match today - day {
        _ if (0..600).contains(&(now - then)) => "Just now".to_owned(),
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ if date.0 == date_from_days(today).0 => facts::day_name(date),
        _ => facts::date_name(date),
    }
}

/// Returns whether it was clicked.
fn visit_row(ui: &mut Ui, visit: &Visit, paths: &str, is_here: bool, now: i64) -> bool {
    let p = palette(ui.ctx());
    let sense = if is_here { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), sense);
    let row = rect.expand2(vec2(7.0, 0.0));
    let mut painter = ui.painter().clone();
    if !is_here {
        painter.set_opacity(0.5);
    } else if response.hovered() {
        painter.rect_filled(row, 10, p.raised);
    }
    let kind = visit.spots.first().map_or(Kind::Folder, |s| s.kind);
    let kind = if visit.spots.iter().all(|s| s.kind == kind) { kind } else { Kind::Folder };
    let at = Rect::from_center_size(rect.left_center() + vec2(17.0, 0.0), Vec2::splat(26.0));
    kind.icon().paint_lines(&painter, at, p.pick, 1.6);

    let photos = painter.layout_no_wrap(count(visit.photos, "photo"), regular(12.5), p.text);
    let time = painter.layout_no_wrap(when(visit.when, now), regular(12.5), p.muted);
    let is_filtered = visit.filters.is_on();
    let side = (photos.size().x + if is_filtered { 16.0 } else { 0.0 }).max(time.size().x);
    let y = rect.center().y;
    let left = rect.right() - photos.size().x;
    if is_filtered {
        let icon = Rect::from_center_size(pos2(left - 10.0, y - 9.0), Vec2::splat(11.0));
        Icon::Filter.paint_lines(&painter, icon, LAMP, 2.6);
    }
    painter.galley(pos2(left, y - 1.0 - photos.size().y), photos, p.text);
    painter.galley(pos2(rect.right() - time.size().x, y + 1.0), time, p.muted);

    let name = visit.spots.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" + ");
    let paths = if is_here { paths.to_owned() } else { format!("{paths}, not plugged in") };
    let text =
        Rect::from_min_max(pos2(rect.left() + 44.0, rect.top()), pos2(rect.right() - side - 12.0, rect.bottom()));
    two_lines(&painter, text, &name, &paths);
    theme::focus_ring(ui, &response, row, 10);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, is_here, format!("Open {name}")));
    let tip = if is_here { format!("{paths}\nOpens as you left it") } else { paths };
    let clicked = response.clicked();
    response.on_hover_text(tip);
    clicked
}

/// Says in orange that filters are on. Returns whether to clear them.
fn filter_chip(ui: &mut Ui, text: &str) -> bool {
    let text = theme::layout_text(ui, text, bold(13.0));
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 36.0, 26.0), Sense::click());
    let fill = if response.hovered() { LAMP.lerp_to_gamma(Color32::WHITE, 0.12) } else { LAMP };
    ui.painter().rect_filled(rect, 8, fill);
    ui.painter().galley(rect.left_center() + vec2(9.0, -text.size().y / 2.0), text, DARK_TEXT);
    let cross = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), Vec2::splat(12.0));
    Icon::Cross.paint_lines(ui.painter(), cross, DARK_TEXT, 3.0);
    theme::focus_ring(ui, &response, rect, 8);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear filters"));
    response.on_hover_text("Clear filters").clicked()
}

/// The year, how long, and the dates.
fn time_span(first: &Photo, last: &Photo) -> [String; 3] {
    let (a, b) = (facts::date(first), facts::date(last));
    let days = (last.time / 86400.0).floor() - (first.time / 86400.0).floor() + 1.0;
    if days < 2.0 {
        return [a.0.to_string(), facts::clocks(first, last), facts::day_name(a)];
    }
    let years = if a.0 == b.0 { a.0.to_string() } else { format!("{} – {}", a.0, b.0) };
    let to = if (a.0, a.1) == (b.0, b.1) { b.2.to_string() } else { facts::day_name(b) };
    [years, format!("{days} days"), format!("{} – {to}", facts::day_name(a))]
}

fn paint_span(ui: &mut Ui, span: Option<[String; 3]>) {
    let p = palette(ui.ctx());
    let [year, long, dates] = span.unwrap_or_default();
    let (year, long) = (theme::layout_text(ui, year, regular(12.0)), theme::layout_text(ui, long, regular(12.0)));
    let dates = theme::layout_text(ui, dates, heavy(18.0));
    let width = dates.size().x.max(year.size().x + 12.0 + long.size().x);
    let (rect, _) = ui.allocate_exact_size(vec2(27.0 + width, 36.0), Sense::hover());
    if dates.size().x == 0.0 {
        return;
    }
    let icon = Rect::from_center_size(rect.left_center() + vec2(9.0, 0.0), Vec2::splat(18.0));
    Icon::Calendar.paint(ui.painter(), icon, p.muted);
    let left = rect.left() + 27.0;
    let top = rect.center().y - 18.0;
    ui.painter().galley(pos2(left, top), year, p.muted);
    ui.painter().galley(pos2(left + width - long.size().x, top), long, p.muted);
    ui.painter().galley(pos2(left, top + 14.0), dates, p.text);
}

/// Formats, cameras and lenses side by side, each with its number of photos.
fn summary_lists(ui: &mut Ui, lists: &[(&str, Option<Icon>, Vec<(String, usize)>)]) {
    const ROW: f32 = 21.0;
    const SPACE: f32 = 26.0;
    let p = palette(ui.ctx());
    let longest = lists.iter().map(|(.., list)| list.len().min(LIST)).max().unwrap_or(0).max(3);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * longest as f32), Sense::hover());

    // each as wide as it needs; the widest gives way if there is no room
    let number = |n: usize| theme::layout_text(ui, n.to_string(), regular(13.0));
    let icon_width = |icon: &Option<Icon>| if icon.is_some() { 27.0 } else { 0.0 };
    let mut widths: Vec<f32> = lists
        .iter()
        .map(|(_, icon, list)| {
            let row = |(value, n): &(String, usize)| {
                theme::layout_text(ui, value.as_str(), regular(14.0)).size().x + 14.0 + number(*n).size().x
            };
            icon_width(icon) + list.iter().take(LIST).map(row).fold(60.0, f32::max)
        })
        .collect();
    let room = area.width() - SPACE * (lists.len() - 1) as f32;
    while widths.iter().sum::<f32>() > room + 0.5 {
        let over = widths.iter().sum::<f32>() - room;
        let widest = widths.iter().copied().fold(0.0, f32::max);
        let next = widths.iter().copied().filter(|w| *w < widest - 0.5).fold(0.0, f32::max);
        let many = widths.iter().filter(|w| **w >= widest - 0.5).count() as f32;
        let cut = (over / many).min(widest - next).max(0.5);
        widths.iter_mut().filter(|w| **w >= widest - 0.5).for_each(|w| *w -= cut);
    }
    let spare = ((room - widths.iter().sum::<f32>()) / lists.len() as f32).min(20.0);

    let mut left = area.left();
    for ((name, icon, list), width) in lists.iter().zip(&widths) {
        let rect = Rect::from_min_size(pos2(left, area.top()), vec2(*width, area.height()));
        left = rect.right() + SPACE + spare;
        if let Some(icon) = icon {
            let at = Rect::from_center_size(pos2(rect.left() + 9.0, rect.top() + ROW / 2.0), Vec2::splat(19.0));
            icon.paint_lines(ui.painter(), at, p.muted, 1.8);
        }
        let text_left = rect.left() + icon_width(icon);
        let fitting = if list.len() > LIST { LIST - 1 } else { LIST };
        let mut is_cut = list.len() > fitting;
        for (i, (value, n)) in list.iter().take(fitting).enumerate() {
            let y = rect.top() + ROW * (i as f32 + 0.5);
            let n = number(*n);
            let room = rect.right() - text_left - n.size().x - 12.0;
            let text = theme::fit_text(ui.painter(), value, regular(14.0), p.text, room);
            is_cut |= text.elided;
            ui.painter().galley(pos2(rect.right() - n.size().x, y - n.size().y / 2.0), n, p.muted);
            ui.painter().galley(pos2(text_left, y - text.size().y / 2.0), text, p.text);
        }
        if list.len() > fitting {
            let text = theme::layout_text(ui, format!("and {} more", list.len() - fitting), regular(13.0));
            let y = rect.top() + ROW * (fitting as f32 + 0.5) - text.size().y / 2.0;
            ui.painter().galley(pos2(text_left, y), text, p.muted);
        }
        let response = ui.interact(rect, ui.scope_id().with(*name), Sense::hover());
        if is_cut {
            let lines: Vec<String> = list.iter().map(|(value, n)| format!("{value}: {n}")).collect();
            response.on_hover_text(format!("{name}\n{}", lines.join("\n")));
        } else {
            response.on_hover_text(*name);
        }
    }
}

/// The photo at `at`, or the nearest one in `range` that was read already.
fn nearest<'a>(
    photos: &[Option<(usize, &'a Photo)>],
    at: usize,
    range: std::ops::Range<usize>,
) -> Option<(usize, &'a Photo)> {
    let sides = (0..range.len()).flat_map(|by| [at.checked_add(by), at.checked_sub(by)]);
    sides.flatten().filter(|i| range.contains(i)).find_map(|i| photos[i])
}

/// Days and even times under the timeline, where they begin. While the folder is read they stay
/// as they are from the first photos on, so that nothing moves.
fn paint_times(
    ui: &Ui,
    rect: Rect,
    photos: &[Option<(usize, &Photo)>],
    early: &mut Vec<Mark>,
    is_reading: bool,
) {
    let p = palette(ui.ctx());
    let layout = |text: String, is_day: bool| {
        let (font, color) = if is_day { (bold(11.5), p.text) } else { (regular(11.5), p.muted) };
        ui.painter().layout_no_wrap(text, font, color)
    };
    let width = |text: &str, is_day| layout(text.to_owned(), is_day).size().x;
    let widths = Widths {
        all: rect.width(),
        day: width("Mar 28", true),
        clock: width("20:00", false),
        exact: width("20:00:00", false),
    };
    let marks = || {
        let times: Vec<Option<f64>> = photos.iter().map(|photo| photo.map(|(_, photo)| photo.time)).collect();
        timeline::marks(&times, &widths)
    };
    let marks = if is_reading {
        let known = photos.iter().flatten().count();
        if early.is_empty() && known >= photo::FIRST.min(photos.len()) {
            *early = marks();
        }
        early.clone()
    } else {
        marks()
    };
    for mark in &marks {
        let text = match mark.label {
            timeline::Label::Day(day) => layout(facts::day_name(date_from_days(day)), true),
            timeline::Label::Clock(s) => layout(format!("{:02}:{:02}", s / 3600, s / 60 % 60), false),
            timeline::Label::Exact(s) => layout(format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60), false),
        };
        ui.painter().galley(pos2(rect.left() + widths.left(mark), rect.top() + 1.0), text, p.text);
    }
}

/// Returns whether it was clicked.
fn tool(ui: &mut Ui, width: f32, icon: Icon, name: &str, about: &str, enabled: bool) -> bool {
    let p = palette(ui.ctx());
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 82.0), sense);
    let mut painter = ui.painter().clone();
    if !enabled {
        painter.set_opacity(0.45);
    } else if response.hovered() {
        painter.rect_filled(rect, 14, p.raised);
    }
    painter.rect_stroke(rect, 14, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let at = Rect::from_center_size(rect.left_top() + vec2(25.0, 23.0), Vec2::splat(22.0));
    icon.paint_lines(&painter, at, p.pick, 1.8);
    let title = theme::fit_text(&painter, name, bold(15.5), p.text, width - 50.0);
    painter.galley(rect.left_top() + vec2(44.0, 23.0 - title.size().y / 2.0), title, p.text);
    let about = painter.layout(about.to_owned(), regular(12.5), p.muted, width - 26.0);
    painter.galley(rect.left_top() + vec2(13.0, 41.0), about, p.muted);
    theme::focus_ring(ui, &response, rect, 14);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_say_how_long_ago_they_were() {
        let day = 86400;
        let now = 20_816 * day + 15 * 3600; // Dec 29, 2026
        let ago = |seconds| when(now - seconds, now);
        assert_eq!([ago(30), ago(3600), ago(day), ago(8 * day)], ["Just now", "Today", "Yesterday", "Dec 21"]);
        assert_eq!(ago(400 * day), "Nov 24, 2025");
        // just before midnight
        assert_eq!(when(20_816 * day - 60, 20_816 * day + 3600), "Yesterday");
    }
}
