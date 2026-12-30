//! Renaming on the File Operations page: what the new names are made of on
//! the left, and the names on the right.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, Rect, RectAlign, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::app::{App, Pop};
use crate::cards;
use crate::facts::count;
use crate::file_page::{badge_on, foot, page_title};
use crate::icons::Icon;
use crate::loader::Size;
use crate::name_editor::{self, NameEditor};
use crate::names::{self, Chip, Naming, Row, Search, Taken, Token};
use crate::operations::{nothing, rows};
use crate::photo::{self, Photo};
use crate::theme::{self, Btn, Look, bold, caption, palette, regular};

pub struct Rename {
    pub editor: NameEditor,
    search: Search,
    /// Whether the name is still the one the page starts with.
    is_first: bool,
    only_changes: bool,
    rows: Vec<Row>,
    is_pattern_ok: bool,
    /// The photos, marks and ticks that `rows` were made for.
    pub made_for: Option<(u64, u64, u64)>,
}

impl Default for Rename {
    fn default() -> Self {
        let mut rename = Rename {
            editor: NameEditor::default(),
            search: Search::default(),
            is_first: true,
            only_changes: false,
            rows: Vec::new(),
            is_pattern_ok: true,
            made_for: None,
        };
        rename.start_name();
        rename
    }
}

impl Rename {
    /// The first name is a whole one, so a search starts without it.
    fn start_name(&mut self) {
        let whole = names::presets().swap_remove(0).1;
        self.editor.field.set(if self.search.is_empty() { &whole } else { &[] });
    }

    fn edited(&mut self) {
        self.is_first = false;
        self.made_for = None;
    }
}

impl App {
    /// Works out the new names, if something changed since the last time.
    fn make_names(&mut self) {
        if self.operations.is_stale {
            let sent = self.file_page.sent.clone();
            self.look_up_files(&sent);
            self.file_page.rename.made_for = None;
        }
        let page = &mut self.file_page;
        let made_for = (self.cull.version, self.stamp, page.off_version);
        if page.rename.made_for == Some(made_for) {
            return;
        }
        page.rename.made_for = Some(made_for);
        let picked = &page.sent;
        let operations = &self.operations;
        let photos: Vec<(usize, &Photo)> = picked.iter().map(|i| (*i, &self.cull.photos[*i])).collect();
        // names of photos, also of kinds NIPP can't open, and of .xmp files
        // that belong to none of these photos
        let own: HashMap<PathBuf, HashSet<String>> = {
            let mut own: HashMap<PathBuf, HashSet<String>> = HashMap::new();
            for (_, photo) in &photos {
                let files = operations.files_of(photo).into_iter().map(|name| name.to_lowercase());
                own.entry(photo.folder().to_owned()).or_default().extend(files);
            }
            own
        };
        let mut taken = Taken::new();
        for (folder, files) in &operations.disk {
            let is_other = |name: &&String| !own.get(folder).is_some_and(|own| own.contains(*name));
            let is_photo = |name: &&String| photo::is_photo_or_marks(Path::new(name));
            for name in files.keys().filter(is_other).filter(is_photo) {
                taken.insert((folder.clone(), names::stem(name).to_owned()));
            }
        }
        let naming = Naming {
            pieces: &page.rename.editor.field.pieces(),
            search: &page.rename.search,
            letters: page.rename.editor.letters,
            once: page.once,
        };
        (page.rename.rows, page.rename.is_pattern_ok) = names::plan(&photos, &page.off, &naming, &taken);
    }

    pub fn rename_panel(&mut self, ui: &mut Ui, area: Rect) {
        self.make_names();
        let height = if ui.ctx().content_rect().height() < 700.0 { 50.0 } else { 58.0 };
        let has_error = self.rename_error().is_some();
        let low = foot(ui, area, height + if has_error { 48.0 } else { 0.0 });
        let body = area.with_max_y(low.top() - 10.0);
        let mut flow = ui.new_child(egui::UiBuilder::new().max_rect(body.expand2(vec2(4.0, 0.0))));
        flow.shrink_clip_rect(body.expand(4.0));
        ScrollArea::vertical().id_salt("rename").auto_shrink(false).show(&mut flow, |ui| {
            let inner = egui::Frame::new().inner_margin(egui::Margin { left: 4, right: 4, top: 1, bottom: 0 });
            inner.show(ui, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing.y = 7.0;
                let top = ui.cursor().top();
                self.search_box(ui);
                ui.add_space(3.0);
                theme::separator(ui);
                ui.add_space(3.0);
                self.name_box(ui, body.height() - (ui.cursor().top() - top));
            });
        });
        self.make_names();
        self.rename_foot(ui, low);
    }

    fn search_box(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let rename = &mut self.file_page.rename;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            theme::title(ui, "Search for");
            caption(ui, "Optional");
        });
        let size = vec2(ui.available_width(), theme::CONTROL);
        let search = &mut rename.search;
        let field = theme::text_field(ui, &mut search.text, "Empty: replace the whole name", size);
        let mut changed = field.changed();
        if !rename.is_pattern_ok {
            ui.painter().rect_stroke(field.rect, 10, Stroke::new(2.0, p.reject), StrokeKind::Inside);
        }
        if !search.is_empty() && theme::clear_button(ui, field.rect, "Clear the search") {
            search.text.clear();
            field.request_focus();
            changed = true;
        }
        if changed && rename.is_first {
            rename.start_name();
        }
        if !rename.is_pattern_ok {
            let text = "This regular expression isn't complete, or uses something NIPP doesn't know";
            ui.label(RichText::new(text).font(regular(13.0)).color(p.error));
        }
        let has_text = !rename.search.is_empty();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 6.0);
            let search = &mut rename.search;
            for (on, name, tip) in [
                (&mut search.regex, "Regex", &REGEX),
                (&mut search.every, "Every match", &EVERY_MATCH),
                (&mut search.match_case, "Match case", &MATCH_CASE),
            ] {
                let (flipped, response) = ui.add_enabled_ui(has_text, |ui| theme::tiny_switch(ui, on, name)).inner;
                changed |= flipped;
                explain(response, tip);
            }
        });
        if changed {
            rename.made_for = None;
        }
    }

    fn name_box(&mut self, ui: &mut Ui, height: f32) {
        let has_search = !self.file_page.rename.search.is_empty();
        let title = if has_search { "Replace with" } else { "New name" };
        let start = ui.cursor().top();
        let edited = self.file_page.rename.editor.edited(&self.settings.more).map(|name| format!("Editing {name}"));
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            theme::title(ui, title);
            ui.with_layout(theme::row_layout_right(), |ui| {
                let text = edited.as_deref().unwrap_or("Presets");
                let button = Btn::new(text).end_icon(Icon::Down).small().on(edited.is_some()).show(ui);
                self.popup(Pop::NamePresets, &button, RectAlign::BOTTOM_END, 330.0, |app, ui| {
                    let page = &mut app.file_page;
                    let photos: Vec<(usize, &Photo)> = on(&page.sent, &page.off, &app.cull.photos);
                    let about = page.about(&photos, &app.cull.photos, app.cull.version);
                    if page.rename.editor.show_presets(ui, &about, &mut app.settings.more, 380.0) {
                        page.rename.edited();
                    }
                });
            });
        });
        let page = &mut self.file_page;
        let photos: Vec<(usize, &Photo)> = on(&page.sent, &page.off, &self.cull.photos);
        let about = page.about(&photos, &self.cull.photos, self.cull.version);
        let hint = if has_search { "Empty: remove what was found" } else { "Type text, or add tokens" };
        let editor = &mut page.rename.editor;
        // what is put in the place of a part has no ending
        editor.no_ending = has_search;
        let mut changed = editor.show_field(ui, &about, title, hint, false);
        // how the photo in the example ends up
        let row = about.sample.and_then(|(id, ..)| page.rename.rows.iter().find(|r| r.photo == id));
        let job = match row {
            _ if has_search && editor.field.is_empty() => {
                LayoutJob::simple("Nothing: removes what was found".into(), regular(13.5), palette(ui.ctx()).muted, 1e4)
            }
            Some(row) if !editor.field.is_empty() => name_editor::path_words(ui, "", "", &row.new, &row.ending, 13.5),
            _ => LayoutJob::simple("No name yet".into(), regular(13.5), palette(ui.ctx()).muted, 1e4),
        };
        ui.label(job);
        let used = ui.cursor().top() - start;
        let list = (height - used - theme::FIELD - 14.0).max(190.0);
        changed |= editor.show_tokens(ui, &about, &mut self.settings.more, list);
        changed |= editor.show_letters(ui);
        if changed {
            page.rename.edited();
        }
    }

    /// Why nothing can be renamed, and whether a counter would help.
    fn rename_error(&self) -> Option<(String, bool)> {
        let page = &self.file_page;
        let photos: Vec<(usize, &Photo)> = on(&page.sent, &page.off, &self.cull.photos);
        let dead = names::dead_tokens(&page.rename.editor.field.pieces(), &photos, page.once);
        if !dead.is_empty() {
            return Some((format!("{}. Take it out of the name.", names::about_dead(&dead)), false));
        }
        let bad: Vec<&Row> = page.rename.rows.iter().filter(|r| r.on && r.problem.is_some()).collect();
        let twins = bad.iter().any(|r| r.is_twin);
        let why = match bad.first()?.problem {
            _ if twins => "A counter tells photos with the same name apart.".to_owned(),
            problem => format!("{}.", problem.unwrap_or_default()),
        };
        Some((format!("{} can't be used. {why}", count(bad.len(), "name")), twins))
    }

    fn rename_foot(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        let error = self.rename_error();
        let mut line = area;
        if let Some((text, twins)) = &error {
            let rect = area.with_max_y(area.top() + 40.0);
            line.min.y = rect.bottom() + 8.0;
            let fill = p.surface.lerp_to_gamma(p.reject, 0.14);
            ui.painter().rect(rect, 10, fill, Stroke::new(1.0, p.reject), StrokeKind::Inside);
            theme::area(ui, rect.shrink2(vec2(10.0, 2.0)), theme::row_layout_right(), |ui| {
                if *twins && Btn::new("Add a counter").small().show(ui).clicked() {
                    let field = &mut self.file_page.rename.editor.field;
                    let separator = if field.is_empty() { "" } else { "_" };
                    field.add_at_end(separator, Chip::new(Token::Counter));
                    self.file_page.rename.edited();
                }
                let left = ui.available_rect_before_wrap();
                let wrapped = ui.painter().layout(text.clone(), regular(12.5), p.text, left.width() - 8.0);
                let at = left.left_center() - vec2(0.0, wrapped.size().y / 2.0);
                ui.painter().galley(at, wrapped, p.text);
            });
        }
        let rename = &self.file_page.rename;
        let changing = rename.rows.iter().filter(|r| r.changes() && r.problem.is_none()).count();
        let found = rename.rows.iter().filter(|r| !r.hits.is_empty()).count();
        let text = match () {
            _ if error.is_some() => String::new(),
            _ if !rename.search.is_empty() && rename.is_pattern_ok => {
                format!("Found in {}, {changing} will get a new name", count(found, "photo"))
            }
            _ => format!("{changing} of {} will get a new name", count(rename.rows.len(), "photo")),
        };
        let (mut go, mut undo) = (false, false);
        theme::area(ui, line, theme::row_layout_right(), |ui| {
            let name = format!("Rename {}", count(changing, "photo"));
            let ready = changing > 0 && error.is_none();
            go = ui.add_enabled_ui(ready, |ui| Btn::new(&name).look(Look::Primary).show(ui).clicked()).inner;
            let n = self.operations.undo.len();
            if n > 0 {
                let tip = format!("Give {} the old name back", count(n, "photo"));
                undo = Btn::new("Undo last").padding(10.0).tip(&tip).show(ui).clicked();
            }
            let left = ui.available_rect_before_wrap();
            let text = ui.painter().layout(text, regular(13.0), p.muted, left.width() - 8.0);
            ui.painter().galley(left.left_center() - vec2(0.0, text.size().y / 2.0), text, p.muted);
        });
        if go {
            let rows = self.file_page.rename.rows.iter().filter(|r| r.changes());
            self.rename_photos(rows.map(|r| (r.photo, r.new.clone())).collect());
        } else if undo {
            self.undo_rename();
        }
    }

    pub fn name_list(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        let top = area.with_max_y(area.top() + 26.0);
        let n = self.file_page.sent.len();
        page_title(ui, top, "New names", &count(n, "photo"));
        theme::area(ui, top, theme::row_layout_right(), |ui| {
            let on = &mut self.file_page.rename.only_changes;
            theme::tiny_switch(ui, on, "Only changes");
        });

        let rows_now = &self.file_page.rename.rows;
        let total = rows_now.len();
        let ticked = rows_now.iter().filter(|r| r.on).count();
        let ids: Vec<usize> = rows_now.iter().map(|r| r.photo).collect();
        let shown: Vec<usize> = (0..total)
            .filter(|i| !self.file_page.rename.only_changes || rows_now[*i].changes() || rows_now[*i].problem.is_some())
            .collect();

        let head = Rect::from_min_size(top.left_bottom() + vec2(0.0, 6.0), vec2(area.width(), 24.0));
        let list = Rect::from_min_max(head.left_bottom() + vec2(0.0, 4.0), area.max);

        // columns: tick, picture, name now, new name
        let names_left = 12.0 + 18.0 + 11.0 + 54.0 + 11.0;
        let names = list.width() - 8.0 - names_left - 12.0 - 11.0;
        let old = names_left..names_left + names / 2.4;
        let new = old.end + 11.0..names_left + names + 11.0;

        let all_on =
            if ticked == total { Some(true) } else { (ticked > 0).then_some(false).map_or(Some(false), |_| None) };
        let box_at = pos2(head.left() + 21.0, head.center().y);
        let tick_all = ui.interact(
            Rect::from_center_size(box_at, Vec2::splat(22.0)),
            ui.scope_id().with("tick all"),
            if total > 0 { Sense::click() } else { Sense::hover() },
        );
        theme::paint_tick(ui.painter(), box_at, if total == 0 { Some(false) } else { all_on });
        theme::focus_ring(ui, &tick_all, tick_all.rect.shrink(3.0), 4);
        if tick_all.on_hover_text("Rename all or none").clicked() {
            if ticked == total {
                self.file_page.off.extend(&ids);
            } else {
                self.file_page.off.clear();
            }
            self.file_page.off_version += 1;
        }
        for (text, range) in [("Name now", &old), ("New name", &new)] {
            let at = pos2(head.left() + range.start, head.center().y);
            ui.painter().text(at, Align2::LEFT_CENTER, text, bold(12.0), p.muted);
        }

        ui.painter().rect_filled(list, 10, p.background);
        if shown.is_empty() {
            nothing(ui, list, if total > 0 { "No names change" } else { "No photos left here" });
        }
        let mut flipped = None;
        rows(ui, list, shown.len(), |ui, row, rect| {
            let row = &self.file_page.rename.rows[shown[row]];
            let photo = &self.cull.photos[row.photo];
            self.loader.want(row.photo, photo, Size::Small, 2);
            let response = ui.interact(rect, ui.scope_id().with(("name", row.photo)), Sense::click());
            if response.clicked() {
                flipped = Some(row.photo);
            }
            let fade = |c: Color32| if row.on { c } else { c.gamma_multiply(0.5) };
            let at = |x: f32| pos2(rect.left() + x, rect.center().y);
            theme::paint_tick(ui.painter(), at(21.0), Some(row.on));
            theme::focus_ring(ui, &response, Rect::from_center_size(at(21.0), Vec2::splat(16.0)), 4);
            let thumb = Rect::from_center_size(at(41.0 + 27.0), vec2(54.0, 36.0));
            cards::paint_cover(ui.painter(), &mut self.loader, row.photo, photo, thumb, 5.into());
            badge_on(ui, &self.places, photo, thumb);

            let text = |name: &str, marked: &[Range<usize>], font: egui::FontId, color: Color32, width: f32| {
                let mut job = LayoutJob::default();
                let plain = TextFormat::simple(font.clone(), fade(color));
                let dark = Color32::from_rgb(0x20, 0x22, 0x25);
                let mark = TextFormat { background: fade(p.pick), ..TextFormat::simple(font, dark) };
                let mut from = 0;
                for range in marked {
                    job.append(&name[from..range.start], 0.0, plain.clone());
                    job.append(&name[range.clone()], 0.0, mark.clone());
                    from = range.end;
                }
                job.append(&name[from..], 0.0, plain);
                job.append(&row.ending, 0.0, TextFormat::simple(regular(13.0), fade(p.muted)));
                job.wrap = TextWrapping::truncate_at_width(width);
                ui.painter().layout_job(job)
            };
            let now = text(&row.old, &row.hits, regular(13.0), p.text, old.end - old.start);
            let mut is_cut = now.elided;
            ui.painter().galley(at(old.start) - vec2(0.0, now.size().y / 2.0), now, p.text);
            let width = new.end - new.start;
            if !row.on {
                ui.painter().text(at(new.start), Align2::LEFT_CENTER, "Not renamed", regular(13.0), fade(p.muted));
            } else {
                let (font, color) = match row {
                    Row { problem: Some(_), .. } => (bold(13.0), p.error),
                    row if row.changes() => (bold(13.0), p.text),
                    _ => (regular(13.0), p.muted),
                };
                let name = text(&row.new, &row.put, font, color, width);
                is_cut |= name.elided;
                let others: Vec<String> = self.operations.files_of(photo)[1..]
                    .iter()
                    .map(|name| name[names::stem(name).len()..].to_owned())
                    .collect();
                let (second, color) = match row.problem {
                    Some(problem) => (problem.to_owned(), p.error),
                    None if others.is_empty() => (String::new(), p.muted),
                    None => (format!("and {}", others.join(" ")), p.muted),
                };
                let is_alone = second.is_empty();
                let second = theme::fit_text(ui.painter(), &second, regular(11.5), color, width);
                let height = name.size().y + if is_alone { 0.0 } else { second.size().y };
                let start = at(new.start) - vec2(0.0, height / 2.0);
                let below = start + vec2(0.0, name.size().y);
                ui.painter().galley(start, name, p.text);
                if !is_alone {
                    ui.painter().galley(below, second, p.text);
                }
            }
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, row.on, &row.old));
            if is_cut {
                let both = format!("{}{1}\n{2}{1}", row.old, row.ending, row.new);
                response.on_hover_text_at_pointer(both);
            }
        });
        if let Some(photo) = flipped {
            let skip = &mut self.file_page.off;
            if !skip.remove(&photo) {
                skip.insert(photo);
            }
            self.file_page.off_version += 1;
        }
    }
}

/// The photos whose ticks are on.
pub fn on<'a>(sent: &[usize], off: &HashSet<usize>, photos: &'a [Photo]) -> Vec<(usize, &'a Photo)> {
    sent.iter().filter(|i| !off.contains(i)).map(|i| (*i, &photos[*i])).collect()
}

/// What a switch does, with an example. In the examples, parts between two
/// "|" are highlighted.
struct Tip {
    about: &'static str,
    example: &'static [(&'static str, &'static str)],
}

const REGEX: Tip = Tip {
    about: "Search with a pattern (regular expression) instead of plain text.",
    example: &[
        ("Search", "(\\d+)_(\\d+)"),
        ("Replace", "$2_$1"),
        ("Off", "looks for exactly this text"),
        ("On", "IMG_|2026_001| becomes IMG_|001_2026|"),
    ],
};
const EVERY_MATCH: Tip = Tip {
    about: "Replace the text everywhere in a name, or only the first time it appears.",
    example: &[
        ("Search", "_"),
        ("Replace", "-"),
        ("Before", "IMG_2026_001"),
        ("On", "IMG|-|2026|-|001"),
        ("Off", "IMG|-|2026_001"),
    ],
};
const MATCH_CASE: Tip = Tip {
    about: "Tell capital and small letters apart.",
    example: &[("Search", "dsc"), ("On", "finds |dsc|_001, not DSC_001"), ("Off", "finds |dsc|_001 and |DSC|_001")],
};

fn explain(response: Response, tip: &Tip) {
    let content = |ui: &mut Ui| {
        let p = palette(ui.ctx());
        ui.set_max_width(330.0);
        ui.spacing_mut().item_spacing = vec2(14.0, 3.0);
        ui.label(RichText::new(tip.about).font(bold(13.0)));
        ui.add_space(3.0);
        egui::Grid::new("example").num_columns(2).min_row_height(18.0).show(ui, |ui| {
            for (name, text) in tip.example {
                let (font, color) = match *name {
                    "On" => (bold(13.0), p.keep),
                    "Off" => (bold(13.0), p.reject),
                    _ => (regular(13.0), p.muted),
                };
                ui.label(RichText::new(*name).font(font).color(color));
                let mut job = LayoutJob::default();
                for (i, part) in text.split('|').enumerate() {
                    let mut format = TextFormat::simple(regular(13.0), p.text);
                    if i % 2 == 1 {
                        format.background = p.pick;
                        format.color = Color32::from_rgb(0x20, 0x22, 0x25);
                    }
                    job.append(part, 0.0, format);
                }
                ui.label(job);
                ui.end_row();
            }
        });
    };
    response.on_hover_ui(content).on_disabled_hover_ui(content);
}
