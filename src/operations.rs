//! The quick way to delete, on the Photos page: photos that are both shown by
//! the filters and selected. Also parts that File Operations uses as well.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, CursorIcon, Event, EventFilter, Key, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

use crate::app::App;
use crate::cards;
use crate::cull::Doomed;
use crate::facts::{self, count};
use crate::file_page::Purge;
use crate::icons::Icon;
use crate::loader::Size;
use crate::marks::Flag;
use crate::names;
use crate::photo::Photo;
use crate::tasks::Op;
use crate::theme::{self, Btn, Look, bold, caption, heavy, palette, regular};

pub struct Operations {
    /// Names of the files in the folders of the photos, by their lowercase.
    pub disk: HashMap<PathBuf, HashMap<String, String>>,
    /// Whether the files have to be looked up again.
    pub is_stale: bool,
    doomed: Doomed,
    typed: Words,
    /// Photos that were renamed last, and their names before.
    pub undo: Vec<(PathBuf, String)>,
}

/// The words that have to be typed before something is gone for good.
#[derive(Default)]
pub struct Words {
    pub text: String,
    /// When someone tried to paste them.
    pasted: Option<Instant>,
}

impl Default for Operations {
    fn default() -> Self {
        Operations {
            disk: HashMap::new(),
            is_stale: true,
            doomed: Doomed::Rejected,
            typed: Words::default(),
            undo: Vec::new(),
        }
    }
}

impl Operations {
    /// Looks up the files again.
    pub fn refresh(&mut self) {
        self.is_stale = true;
    }

    /// The names of all files that belong to a photo, itself first.
    pub fn files_of(&self, photo: &Photo) -> Vec<String> {
        let mut files = vec![photo.name.clone()];
        let Some(disk) = self.disk.get(photo.folder()) else { return files };
        let jpeg = photo.files.jpeg.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_lowercase());
        let sidecar = (photo.form != crate::files::Form::Jpeg).then(|| format!("{}.xmp", names::stem(&photo.name).to_lowercase()));
        files.extend(jpeg.into_iter().chain(sidecar).filter_map(|name| disk.get(&name).cloned()));
        files
    }
}

impl Doomed {
    pub fn title(self) -> &'static str {
        match self {
            Doomed::Rejected => "Delete rejected",
            Doomed::Unmarked => "Delete unmarked",
            Doomed::NonKeep => "Delete non-keep",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Doomed::Rejected => "Photos marked Reject.",
            Doomed::Unmarked => "Photos with no marks at all.",
            Doomed::NonKeep => "Every photo not marked Keep, even with stars, colors or keywords.",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Doomed::Rejected => Icon::DeleteRejected,
            Doomed::Unmarked => Icon::DeleteUnmarked,
            Doomed::NonKeep => Icon::DeleteOthers,
        }
    }

    /// What has to be typed.
    fn words(self) -> String {
        self.title().to_lowercase()
    }
}

/// How large the window is, without its margins.
pub fn size(ctx: &egui::Context) -> Vec2 {
    let screen = ctx.content_rect().size();
    vec2((screen.x * 0.96).min(1120.0) - 44.0, (screen.y * 0.95).min(780.0) - 40.0)
}

const GAP: f32 = 11.0;
pub const ROW: f32 = 44.0;

impl App {
    pub fn open_operations(&mut self) {
        self.operations.refresh();
        self.operations.typed.text.clear();
        self.dialog = Some(crate::dialogs::Dialog::Operations);
    }

    /// Photos to delete here, without those a job deletes or moves already.
    fn doomed_here(&self, which: Doomed) -> Vec<usize> {
        self.cull.doomed(which).into_iter().filter(|i| !self.jobs.is_leaving(*i)).collect()
    }

    /// Returns whether to close the window.
    pub fn operations_dialog(&mut self, ui: &mut Ui) -> bool {
        let picked = self.cull.targets();
        if self.operations.is_stale {
            self.look_up_files(&picked);
        }
        let (area, _) = ui.allocate_exact_size(size(ui.ctx()), Sense::hover());
        let head = area.with_max_y(area.top() + 36.0);
        let mut close = false;
        theme::area(ui, head, theme::row_layout_right(), |ui| {
            close = theme::icon_button(ui, Icon::Cross, "Close (Esc)").clicked();
            if Btn::new("More options").height(32.0).tip("Delete in File Operations").show(ui).clicked() {
                self.send_to(Op::Delete, picked.clone());
                self.file_page.purge = Purge::of(self.operations.doomed);
                close = true;
            }
        });
        theme::area(ui, head.with_max_x(head.right() - 170.0), theme::row_layout(), |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            ui.label(RichText::new("Delete photos").font(heavy(21.0)));
            let p = palette(ui.ctx());
            let shown = self.cull.order.len();
            let filtered = if self.cull.filters.is_on() { " shown by the filters" } else { "" };
            let mut job = LayoutJob::default();
            let mut add = |text: String, font, color| job.append(&text, 0.0, TextFormat::simple(font, color));
            add(format!("{} selected", picked.len()), bold(14.0), p.text);
            add(format!(" of {}{filtered}", count(shown, "photo")), regular(14.0), p.muted);
            if picked.len() < shown {
                let all = self.settings.keys.label(crate::keys::Action::SelectAll);
                if !all.is_empty() {
                    add(format!("   {all} in Photos selects all"), regular(12.5), p.muted);
                }
            }
            job.wrap = TextWrapping::truncate_at_width(ui.available_width());
            ui.label(job);
        });

        let body = area.with_min_y(head.bottom() + 14.0);
        let left = if ui.ctx().content_rect().width() <= 960.0 { 325.0 } else { 350.0 };
        let left = body.with_max_x(body.left() + left);
        let right = body.with_min_x(left.right() + 20.0);
        let doomed = self.doomed_here(self.operations.doomed);
        close |= self.delete_panel(ui, left, &picked, &doomed);
        self.doomed_list(ui, right, &picked, &doomed);
        close
    }

    pub fn look_up_files(&mut self, picked: &[usize]) {
        let mut disk: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
        for i in picked {
            let folder = self.cull.photos[*i].folder();
            if !disk.contains_key(folder) {
                let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
                let names = entries.map(|e| e.file_name().to_string_lossy().into_owned());
                disk.insert(folder.to_owned(), names.map(|name| (name.to_lowercase(), name)).collect());
            }
        }
        self.operations.disk = disk;
        self.operations.is_stale = false;
    }

    /// Returns whether to close the window.
    fn delete_panel(&mut self, ui: &mut Ui, area: Rect, picked: &[usize], doomed: &[usize]) -> bool {
        let p = palette(ui.ctx());
        let which = self.operations.doomed;
        let n = doomed.len();
        let words = which.words();

        // the part that must always be in sight is at the bottom
        let is_all = n > 0 && n == self.cull.count();
        let text_width = area.width() - 28.0 - 26.0 - 13.0;
        let wrap = |text: &str, font, color| ui.painter().layout(text.to_owned(), font, color, text_width);
        let mut warning = vec![
            wrap("This is permanent.", bold(16.0), p.text),
            wrap(&format!("The files skip the {} and can't be restored.", crate::system::BIN), regular(13.0), p.text),
        ];
        if is_all {
            warning.push(wrap("This is every photo in the folder.", bold(13.0), p.text));
        }
        let warning_height = warning.iter().map(|g| g.size().y + 1.0).sum::<f32>() + 22.0;
        let fixed = warning_height + GAP + 20.0 + 4.0 + 42.0 + GAP + 42.0;

        let mut flow = ui.new_child(egui::UiBuilder::new().max_rect(area));
        flow.shrink_clip_rect(area.expand(4.0));
        let ui = &mut flow;
        ui.spacing_mut().item_spacing.y = GAP;
        ScrollArea::vertical().id_salt("kinds").max_height(area.height() - fixed - GAP).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            for kind in Doomed::ALL {
                let n = picked.iter().filter(|i| kind.fits(&self.cull.photos[**i].marks)).count();
                if kind_button(ui, kind.icon(), kind.title(), kind.about(), n, kind == which) && kind != which {
                    self.operations.doomed = kind;
                    self.operations.typed.text.clear();
                }
            }
            ui.add_space(4.0);
            self.about_doomed(ui, doomed);
        });

        permanent(ui, warning, warning_height);
        let (entered, is_sure) = self.operations.typed.show(ui, &words, n > 0);
        let mut text = format!("Delete {}", count(n, "photo"));
        if area.height() < 560.0 && n > 0 {
            // the summary above may be scrolled out of sight
            let bytes: u64 = doomed.iter().map(|i| self.cull.photos[*i].bytes).sum();
            text += &format!(", {}", facts::size(bytes));
        }
        let button = ui
            .add_enabled_ui(is_sure, |ui| {
                Btn::new(&text).look(Look::Danger).height(42.0).width(area.width()).show(ui).clicked()
            })
            .inner;
        if is_sure && (entered || button) {
            self.delete_photos(doomed);
            return true;
        }
        false
    }

    /// Where the photos are and how much they take up.
    fn about_doomed(&self, ui: &mut Ui, doomed: &[usize]) {
        let p = palette(ui.ctx());
        let which = self.operations.doomed;
        let mut folders: BTreeMap<String, usize> = BTreeMap::new();
        for i in doomed {
            *folders.entry(self.cull.photos[*i].folder().display().to_string()).or_default() += 1;
        }
        if folders.is_empty() {
            folders.insert(self.settings.folder.display().to_string(), 0);
        }
        let n = doomed.len();
        let bytes: u64 = doomed.iter().map(|i| self.cull.photos[*i].bytes).sum();
        let files: usize = doomed.iter().map(|i| self.operations.files_of(&self.cull.photos[*i]).len()).sum();
        let shown = self.cull.order.iter().filter(|i| which.fits(&self.cull.photos[**i].marks)).count();
        let all = self.cull.live().filter(|i| which.fits(&self.cull.photos[*i].marks)).count();
        let mut notes = Vec::new();
        if files > n {
            notes.push(format!("{files} files with JPEG and .xmp files"));
        }
        if shown > n {
            notes.push(format!("{} more not selected, will stay", shown - n));
        }
        if all > shown {
            notes.push(format!("{} more hidden by the filters, will stay", all - shown));
        }

        egui::Frame::new().fill(p.background).corner_radius(11).inner_margin(egui::Margin::symmetric(13, 10)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                caption(ui, "Deletes from");
                ScrollArea::vertical().id_salt("folders").max_height(84.0).show(ui, |ui| {
                    for (folder, n) in &folders {
                        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                        let n = theme::layout_text(ui, n.to_string(), regular(14.0));
                        let room = rect.width() - n.size().x - 12.0;
                        // the end of a folder's path says the most
                        let name = fit_end(ui, folder, room);
                        let y = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
                        ui.painter().galley(pos2(rect.left(), y(&name)), name, p.text);
                        ui.painter().galley(pos2(rect.right() - n.size().x, y(&n)), n, p.muted);
                        response.on_hover_text(folder);
                    }
                });
                ui.add_space(5.0);
                theme::separator(ui);
                ui.add_space(5.0);
                ui.label(RichText::new(format!("{}, {}", count(n, "photo"), facts::size(bytes))).font(bold(18.0)));
                if !notes.is_empty() {
                    caption(ui, notes.join(". "));
                }
            },
        );
    }

    fn doomed_list(&mut self, ui: &mut Ui, area: Rect, picked: &[usize], doomed: &[usize]) {
        let p = palette(ui.ctx());
        let head = area.with_max_y(area.top() + 24.0);
        let list = area.with_min_y(head.bottom() + 8.0);
        let columns = Columns::new(list.width() - 8.0);
        for (text, range, right) in [
            ("Name", &columns.name, false),
            ("Format", &columns.format, false),
            ("Shot", &columns.shot, false),
            ("Size", &columns.size, true),
            ("Marks", &columns.marks, false),
        ] {
            if range.is_empty() {
                continue;
            }
            let (x, align) = if right { (range.end, Align2::RIGHT_CENTER) } else { (range.start, Align2::LEFT_CENTER) };
            ui.painter().text(pos2(area.left() + x, head.center().y), align, text, bold(12.0), p.muted);
        }
        ui.painter().rect_filled(list, 10, p.background);
        if doomed.is_empty() {
            let text = if picked.is_empty() { "No photos selected" } else { "None of the selected photos" };
            nothing(ui, list, text);
            return;
        }
        rows(ui, list, doomed.len(), |ui, row, rect| {
            let id = doomed[row];
            let photo = &self.cull.photos[id];
            self.loader.want(id, photo, Size::Small, 2);
            let font = regular(if columns.marks.is_empty() { 12.0 } else { 13.0 });
            let left = rect.left();
            let height = if columns.marks.is_empty() { 30.0 } else { 36.0 };
            let thumb = Rect::from_center_size(
                pos2(left + (columns.thumb.start + columns.thumb.end) / 2.0, rect.center().y),
                vec2(columns.thumb.end - columns.thumb.start, height),
            );
            cards::paint_cover(ui.painter(), &mut self.loader, id, photo, thumb, 5.into());
            let mut is_cut = false;
            let mut cell = |range: &Range<f32>, text: &str, right: bool| {
                let text = theme::fit_text(ui.painter(), text, font.clone(), p.text, range.end - range.start);
                is_cut |= text.elided;
                let x = if right { range.end - text.size().x } else { range.start };
                ui.painter().galley(pos2(left + x, rect.center().y - text.size().y / 2.0), text, p.text);
            };
            let format = facts::format(photo);
            let format = if photo.files.jpeg.is_some() { format!("{format} + JPEG") } else { format.to_owned() };
            let shot = format!("{}, {}", facts::date_name(facts::date(photo)), facts::time(photo));
            cell(&columns.name, &photo.name, false);
            cell(&columns.format, &format, false);
            cell(&columns.shot, &shot, false);
            cell(&columns.size, &facts::size(photo.bytes), true);
            if !columns.marks.is_empty() {
                paint_marks(ui, photo, pos2(left + columns.marks.start, rect.center().y));
            }
            let response = ui.interact(rect, ui.scope_id().with(("doomed", row)), Sense::hover());
            response.on_hover_ui_at_pointer(|ui| {
                ui.label(photo.folder().display().to_string());
                ui.label(self.operations.files_of(photo).join(", "));
            });
        });
    }
}

impl Words {
    /// The words to type, and the box for them. Returns whether Enter was
    /// pressed, and whether they are right.
    pub fn show(&mut self, ui: &mut Ui, words: &str, is_on: bool) -> (bool, bool) {
        let p = palette(ui.ctx());
        let width = ui.available_width();
        let (line, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        ui.painter().text(line.left_center(), Align2::LEFT_CENTER, "Type the words to confirm", regular(14.0), p.text);
        if let Some(since) = self.pasted {
            const TIME: Duration = Duration::from_millis(2500);
            match TIME.checked_sub(since.elapsed()) {
                Some(left) => {
                    let text = if width < 380.0 { "Pasting is off" } else { "Please type it, pasting is off" };
                    ui.painter().text(line.right_center(), Align2::RIGHT_CENTER, text, bold(13.0), p.error);
                    ui.ctx().request_repaint_after(left);
                }
                None => self.pasted = None,
            }
        }
        ui.add_space(4.0 - ui.spacing().item_spacing.y);
        let entered = ui.add_enabled_ui(is_on, |ui| self.field(ui, words)).inner;
        (entered, is_on && self.text.to_lowercase() == words)
    }

    /// The box for the words, which stand in it grayed out. Every typed letter
    /// lights up its own, or turns it red. Returns whether Enter was pressed.
    fn field(&mut self, ui: &mut Ui, words: &str) -> bool {
        let p = palette(ui.ctx());
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
        if response.clicked() {
            response.request_focus();
        }
        response.widget_info(|| {
            let label = format!("Type {words} to confirm");
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, label)
        });
        let has_focus = response.has_focus();
        let mut entered = false;
        if has_focus {
            ui.memory_mut(|m| {
                let filter = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
                m.set_focus_lock_filter(response.id, filter);
            });
            for event in ui.input(|i| i.events.clone()) {
                match event {
                    Event::Text(text) => {
                        let room = (words.len() + 6).saturating_sub(self.text.chars().count());
                        self.text.extend(text.chars().filter(|c| !c.is_control()).take(room));
                    }
                    Event::Key { key: Key::Backspace, pressed: true, modifiers, .. } => {
                        if modifiers.command {
                            self.text.clear();
                        } else {
                            self.text.pop();
                        }
                    }
                    Event::Key { key: Key::Enter, pressed: true, repeat: false, .. } => entered = true,
                    Event::Paste(_) => self.pasted = Some(Instant::now()),
                    _ => {}
                }
            }
        }

        let fade = if ui.is_enabled() { 1.0 } else { 0.5 };
        let stroke = if has_focus { Stroke::new(2.0, p.accent) } else { Stroke::new(1.0, p.line) };
        ui.painter().rect(rect, 10, p.background, stroke, StrokeKind::Inside);
        let typed: Vec<char> = self.text.chars().collect();
        let wanted: Vec<char> = words.chars().collect();
        let mut x = rect.left() + 13.0;
        let mut caret = x;
        for i in 0..typed.len().max(wanted.len()) {
            let letter = *wanted.get(i).unwrap_or_else(|| &typed[i]);
            let color = match typed.get(i) {
                None => p.muted.gamma_multiply(0.45),
                Some(c) if wanted.get(i).is_some_and(|w| c.to_lowercase().eq([*w])) => p.text,
                Some(_) => p.reject,
            };
            let galley = ui.painter().layout_no_wrap(letter.to_string(), bold(18.0), color.gamma_multiply(fade));
            let width = galley.size().x + 0.5;
            ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
            if color == p.reject {
                ui.painter().hline(x..=x + width - 1.0, rect.center().y + 13.0, Stroke::new(2.0, p.reject));
            }
            x += width;
            if i + 1 == typed.len() {
                caret = x;
            }
        }
        if has_focus {
            if ui.input(|i| i.time).rem_euclid(1.1) < 0.6 {
                let line = rect.center().y - 11.0..=rect.center().y + 12.0;
                ui.painter().vline(caret, line, Stroke::new(2.0, p.accent));
            }
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        response.on_hover_cursor(CursorIcon::Text);
        entered
    }
}

/// The red box that says that there is no way back.
pub fn permanent(ui: &mut Ui, lines: Vec<std::sync::Arc<egui::Galley>>, height: f32) {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let fill = p.surface.lerp_to_gamma(p.reject, 0.20);
    ui.painter().rect(rect, 11, fill, Stroke::new(1.0, p.reject), StrokeKind::Inside);
    let at = Rect::from_center_size(pos2(rect.left() + 27.0, rect.center().y), Vec2::splat(28.0));
    Icon::Warning.paint(ui.painter(), at, p.reject);
    let mut y = rect.top() + 11.0;
    for line in lines {
        let height = line.size().y + 1.0;
        ui.painter().galley(pos2(rect.left() + 53.0, y), line, p.text);
        y += height;
    }
}

// ---- parts of the window

/// Where the columns of the list of photos to delete are.
struct Columns {
    thumb: Range<f32>,
    name: Range<f32>,
    format: Range<f32>,
    shot: Range<f32>,
    size: Range<f32>,
    /// Empty when there is no room.
    marks: Range<f32>,
}

impl Columns {
    fn new(width: f32) -> Columns {
        let is_wide = width > 600.0;
        let (gap, edge) = if is_wide { (10.0, 12.0) } else { (7.0, 8.0) };
        let [thumb, format, shot, size, marks] =
            if is_wide { [54.0, 96.0, 160.0, 62.0, 74.0] } else { [44.0, 44.0, 142.0, 50.0, 0.0] };
        let gaps = if is_wide { 5.0 } else { 4.0 } * gap;
        let name = (width - 2.0 * edge - gaps - thumb - format - shot - size - marks).max(60.0);
        let mut x = edge;
        let mut next = |width: f32| {
            let range = x..x + width;
            x += width + gap;
            range
        };
        Columns {
            thumb: next(thumb),
            name: next(name),
            format: next(format),
            shot: next(shot),
            size: next(size),
            marks: next(marks),
        }
    }
}

/// A list that scrolls. Only the rows in sight are drawn.
pub fn rows(ui: &mut Ui, list: Rect, count: usize, mut row: impl FnMut(&mut Ui, usize, Rect)) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink2(vec2(0.0, 4.0))));
    child.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt("list").auto_shrink(false).show_rows(&mut child, ROW, count, |ui, range| {
        for i in range {
            let (rect, _) = ui.allocate_exact_size(vec2(list.width() - 8.0, ROW), Sense::hover());
            row(ui, i, rect);
        }
    });
}

pub fn nothing(ui: &Ui, list: Rect, text: &str) {
    let at = list.center_top() + vec2(0.0, 36.0);
    ui.painter().text(at, Align2::CENTER_CENTER, text, regular(14.0), palette(ui.ctx()).muted);
}

/// Text that loses its start where it doesn't fit.
fn fit_end(ui: &Ui, text: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut starts = text.char_indices().map(|(i, _)| i);
    let mut shown = theme::layout_text(ui, text, bold(14.0));
    starts.next();
    while shown.size().x > width
        && let Some(start) = starts.next()
    {
        shown = theme::layout_text(ui, format!("...{}", &text[start..]), bold(14.0));
    }
    shown
}

/// What gets deleted, with how many there are. `about` may be empty.
pub fn kind_button(ui: &mut Ui, icon: Icon, title: &str, about: &str, n: usize, on: bool) -> bool {
    let p = palette(ui.ctx());
    let width = ui.available_width();
    let number = theme::layout_text(ui, n.to_string(), heavy(17.0));
    let name = theme::layout_text(ui, title, bold(14.0));
    let room = width - 13.0 - 30.0 - 11.0 - 11.0 - number.size().x - 13.0;
    let about = ui.painter().layout(about.to_owned(), regular(12.5), p.muted, room);
    let is_short = about.text().is_empty();
    let height = 18.0 + name.size().y + if is_short { 0.0 } else { about.size().y };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let fill = match on {
        true => p.surface.lerp_to_gamma(p.reject, 0.09),
        false if response.hovered() => p.raised,
        false => Color32::TRANSPARENT,
    };
    let stroke = Stroke::new(1.0, if on { p.reject } else { p.line });
    ui.painter().rect(rect, 11, fill, stroke, StrokeKind::Inside);
    let at = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), Vec2::splat(30.0));
    icon.paint_lines(ui.painter(), at, if on { p.reject } else { p.muted }, 1.7);
    let text = pos2(rect.left() + 54.0, rect.top() + 9.0);
    let below = text + vec2(0.0, name.size().y);
    ui.painter().galley(text, name, p.text);
    ui.painter().galley(below, about, p.muted);
    let at = pos2(rect.right() - 13.0 - number.size().x, rect.center().y - number.size().y / 2.0);
    ui.painter().galley(at, number, p.text);
    theme::focus_ring(ui, &response, rect, 11);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, title));
    response.clicked()
}

pub fn paint_marks(ui: &Ui, photo: &Photo, at: egui::Pos2) {
    let p = palette(ui.ctx());
    let marks = &photo.marks;
    let mut x = at.x;
    let icon = |icon: Icon, x: f32, color| {
        icon.paint(ui.painter(), Rect::from_min_size(pos2(x, at.y - 7.0), Vec2::splat(14.0)), color);
    };
    if let Some(flag) = marks.flag {
        let (which, color) = if flag == Flag::Keep { (Icon::Check, p.keep) } else { (Icon::Cross, p.reject) };
        icon(which, x, color);
        x += 18.0;
    }
    if marks.stars > 0 {
        icon(Icon::Star, x, p.muted);
        let n = marks.stars.to_string();
        ui.painter().text(pos2(x + 16.0, at.y), Align2::LEFT_CENTER, n, bold(12.0), p.muted);
        x += 27.0;
    }
    if let Some(tag) = marks.tag {
        ui.painter().rect_filled(Rect::from_min_size(pos2(x, at.y - 5.5), Vec2::splat(11.0)), 3, tag.color());
        x += 15.0;
    }
    if !marks.keywords.is_empty() {
        icon(Icon::Tag, x, p.muted);
    }
}
