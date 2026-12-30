//! File Operations: renames, copies, moves or deletes the photos that were
//! sent here from the Photos page or from Home.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use egui::{Align2, CursorIcon, Id, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::app::{App, Page};
use crate::cards;
use crate::cull::Doomed;
use crate::dialogs::Dialog;
use crate::facts::{self, count};
use crate::files::{PhotoFiles, file_name};
use crate::going::{self, Clash, Given, Going, Out, Plan};
use crate::icons::Icon;
use crate::loader::Size;
use crate::log;
use crate::more::{FILE_LEFT, More, PagePreset};
use crate::name_editor::{self, About, NameEditor, undo_line};
use crate::name_field::NameField;
use crate::names::{self, Letters, Once, Piece};
use crate::operations::{Words, kind_button, nothing, paint_marks, permanent, rows};
use crate::photo::Photo;
use crate::places::{Kind, Place};
use crate::rename::{Rename, on};
use crate::shelves::{Shelves, key};
use crate::system;
use crate::tasks::{self, Item, Job, Op, Order, Part};
use crate::theme::{self, Btn, Label, Look, bold, caption, heavy, palette, regular};
use crate::trees::{Tools, Trees};

/// What gets deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Purge {
    #[default]
    All,
    Marked(Doomed),
    Jpegs,
    Raws,
    /// `.xmp` files whose photo is gone.
    Strays,
}

impl Purge {
    const ALL: [Purge; 7] = [
        Purge::All,
        Purge::Marked(Doomed::Rejected),
        Purge::Marked(Doomed::Unmarked),
        Purge::Marked(Doomed::NonKeep),
        Purge::Jpegs,
        Purge::Raws,
        Purge::Strays,
    ];

    pub fn of(doomed: Doomed) -> Purge {
        Purge::Marked(doomed)
    }

    /// Icon, name, explanation, and the word to type.
    fn about(self) -> (Icon, &'static str, &'static str, &'static str) {
        match self {
            Purge::All => (Icon::Photo, "All photos sent here", "Whatever their marks.", "photos"),
            Purge::Marked(d) => {
                let (name, word) = match d {
                    Doomed::Rejected => ("Rejected", "rejected"),
                    Doomed::Unmarked => ("Unmarked", "unmarked"),
                    Doomed::NonKeep => ("Non-keep", "non-keep"),
                };
                (d.icon(), name, d.about(), word)
            }
            Purge::Jpegs => (Icon::DeleteJpeg, "JPEGs that have a RAW", "The RAW and its marks stay.", "jpegs"),
            Purge::Raws => {
                let about = "The JPEG stays. The .xmp of the RAW goes too.";
                (Icon::DeleteRaw, "RAWs that have a JPEG", about, "raws")
            }
            Purge::Strays => {
                let about = "Their photo is gone. Looks in the whole folder, whatever was sent.";
                (Icon::DeleteXmp, "Leftover .xmp files", about, "xmp")
            }
        }
    }

    fn part(self) -> Part {
        match self {
            Purge::Jpegs => Part::Jpeg,
            Purge::Raws => Part::Raw,
            Purge::Strays => Part::Stray,
            _ => Part::All,
        }
    }

    fn fits(self, photo: &Photo) -> bool {
        match self {
            Purge::All => true,
            Purge::Marked(doomed) => doomed.fits(&photo.marks),
            Purge::Jpegs | Purge::Raws => photo.is_raw() && photo.files.jpeg.is_some(),
            Purge::Strays => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Stray {
    path: PathBuf,
    size: u64,
}

/// All `.xmp` files in these folders that belong to no other file there.
fn find_strays(folders: &[PathBuf]) -> Vec<Stray> {
    let mut found = Vec::new();
    let mut names: HashMap<PathBuf, Vec<(String, u64)>> = HashMap::new();
    for entry in folders.iter().flat_map(|f| walkdir::WalkDir::new(f)).flatten().filter(|e| e.file_type().is_file()) {
        let folder = entry.path().parent().unwrap_or(Path::new("")).to_owned();
        let is_marks = entry.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"));
        let size = if is_marks { entry.metadata().map_or(0, |m| m.len()) } else { 0 };
        names.entry(folder).or_default().push((entry.file_name().to_string_lossy().into_owned(), size));
    }
    for (folder, files) in names {
        let is_marks = |name: &str| name.to_lowercase().ends_with(".xmp");
        // some programs write "DSC001.ARW.xmp", others "DSC001.xmp"
        let owners: HashSet<String> = files
            .iter()
            .map(|(name, _)| name.to_lowercase())
            .filter(|name| !is_marks(name))
            .flat_map(|name| [names::stem(&name).to_owned(), name])
            .collect();
        let alone = files.iter().filter(|(n, _)| is_marks(n) && !owners.contains(names::stem(&n.to_lowercase())));
        found.extend(alone.map(|(name, size)| Stray { path: folder.join(name), size: *size }));
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup();
    found
}

/// What a plan was made from.
#[derive(Clone, PartialEq)]
struct MadeFor {
    numbers: [u64; 6],
    clash: Option<Clash>,
    plan: Plan,
    swap: Option<crate::develop::Swap>,
    format: Option<crate::formats::Format>,
}

/// The Copy or the Move page.
#[derive(Default)]
struct Side {
    going: Going,
    made_for: Option<MadeFor>,
    trees: Trees,
    clash: Option<Clash>,
    /// Free bytes on the drive of each place.
    free: Vec<(PathBuf, Option<u64>)>,
}

/// The window for path and name, with the name as it was before.
struct Naming {
    editor: NameEditor,
    before: Vec<Piece>,
    letters: Letters,
}

pub struct FilePage {
    pub sent: Vec<usize>,
    pub op: Op,
    /// Photos whose tick was taken away, and how often that changed.
    pub off: HashSet<usize>,
    pub off_version: u64,
    pub once: Once,
    /// The ending of new files, when exporting and converting.
    made: Option<&'static str>,
    pub rename: Rename,
    pub purge: Purge,
    typed: Words,
    copy: Side,
    moving: Side,
    exporting: Side,
    converting: Side,
    /// The settings of UV/IR Convert before its window was opened.
    pub window: Option<Plan>,
    /// Whether "Done" was clicked there.
    is_done: bool,
    shelves: Option<Shelves>,
    picker: Option<(usize, Receiver<Option<PathBuf>>)>,
    naming: Option<Naming>,
    /// The name of a preset that is about to be kept.
    keeping: Option<String>,
    /// A preset that was deleted, and where it was.
    gone: Option<(PagePreset, usize)>,
    dragged: Option<usize>,
    strays: Vec<Stray>,
    strays_off: HashSet<PathBuf>,
    looking: Option<Receiver<Vec<Stray>>>,
    has_looked: bool,
    /// Drives without a Recycle Bin, for these photos.
    no_bin: Vec<PathBuf>,
    no_bin_for: Option<(u64, u64, usize)>,
    /// How the page looked when a job of it ended.
    ended: Option<(u64, String)>,
}

impl Default for FilePage {
    fn default() -> Self {
        FilePage {
            sent: Vec::new(),
            op: Op::Rename,
            off: HashSet::new(),
            off_version: 0,
            once: Once::default(),
            made: None,
            rename: Rename::default(),
            purge: Purge::All,
            typed: Words::default(),
            copy: Side::default(),
            moving: Side::default(),
            exporting: Side::default(),
            converting: Side::default(),
            window: None,
            is_done: false,
            shelves: None,
            picker: None,
            naming: None,
            keeping: None,
            gone: None,
            dragged: None,
            strays: Vec::new(),
            strays_off: HashSet::new(),
            looking: None,
            has_looked: false,
            no_bin: Vec::new(),
            no_bin_for: None,
            ended: None,
        }
    }
}

impl FilePage {
    /// Looks at the folders again.
    pub fn refresh(&mut self) {
        if let Some(shelves) = &mut self.shelves {
            shelves.forget();
        }
        self.has_looked = false;
        self.no_bin_for = None;
        self.rename.made_for = None;
    }

    /// Follows photos that got other numbers.
    pub fn renumber(&mut self, new: &HashMap<usize, usize>) {
        let now = |i: &usize| new.get(i).copied();
        self.sent = self.sent.iter().filter_map(now).collect();
        self.off = self.off.iter().filter_map(now).collect();
        self.off_version += 1;
        for side in [&mut self.copy, &mut self.moving, &mut self.exporting, &mut self.converting] {
            side.trees.cur = side.trees.cur.as_ref().and_then(now);
        }
    }

    fn side(&mut self, op: Op) -> &mut Side {
        match op {
            Op::Move => &mut self.moving,
            Op::Export => &mut self.exporting,
            Op::Convert => &mut self.converting,
            _ => &mut self.copy,
        }
    }

    /// Where the photos of a page go, as far as that is known.
    pub fn going_of(&mut self, op: Op) -> &Going {
        &self.side(op).going
    }

    /// The photo that the examples are about.
    pub fn set_sample(&mut self, op: Op, photo: Option<usize>) {
        self.side(op).trees.cur = photo;
    }

    pub fn about<'a>(&self, photos: &'a [(usize, &'a Photo)], all: &'a [Photo], version: u64) -> About<'a> {
        let side = match self.op {
            Op::Move => &self.moving,
            Op::Export => &self.exporting,
            Op::Convert => &self.converting,
            _ => &self.copy,
        };
        let cur = side.trees.cur;
        let cur = cur.and_then(|c| photos.iter().position(|(i, _)| *i == c)).unwrap_or(0);
        let sample = match photos.get(cur) {
            Some((id, photo)) => Some((*id, *photo, cur)),
            None => self.sent.first().map(|id| (*id, &all[*id], 0)),
        };
        let stamp = version.wrapping_mul(1_000_003) ^ (self.off_version << 20) ^ self.sent.len() as u64;
        let stamp = stamp ^ self.once.swap.map_or(0, |s| s as u64 + 1) << 50;
        let stamp = stamp ^ self.once.format.map_or(0, |f| f as u64 + 1) << 54;
        About { photos, sample, once: self.once, stamp, made: self.made }
    }
}

/// The title of a part, with something muted after it.
pub fn page_title(ui: &Ui, rect: Rect, title: &str, about: &str) {
    let p = palette(ui.ctx());
    let title = theme::layout_text(ui, title, bold(14.5));
    let x = rect.left() + title.size().x + 8.0;
    ui.painter().galley(rect.left_center() - vec2(0.0, title.size().y / 2.0), title, p.text);
    ui.painter().text(pos2(x, rect.center().y), Align2::LEFT_CENTER, about, regular(13.5), p.muted);
}

/// The lowest part of the left side, under a line.
pub fn foot(ui: &Ui, area: Rect, height: f32) -> Rect {
    let rect = area.with_min_y(area.bottom() - height + 10.0);
    ui.painter().hline(area.x_range(), rect.top() - 10.0, Stroke::new(1.0, palette(ui.ctx()).line));
    rect
}

/// The badge of the card a photo is from, if several are open.
pub fn badge_on(ui: &Ui, places: &[Arc<Place>], photo: &Photo, thumb: Rect) {
    if places.len() > 1 {
        let rect = Rect::from_min_size(thumb.min + vec2(2.0, 2.0), vec2(15.0, 13.0));
        crate::home::paint_badge(ui.painter(), rect, &photo.place.badge, photo.place.color());
    }
}

/// A line of notes under the big sum.
struct Note(String, egui::Color32);

fn is_page(op: Op) -> bool {
    matches!(op, Op::Copy | Op::Move | Op::Export | Op::Convert)
}

impl App {
    // ---- coming and going

    pub fn send_to(&mut self, op: Op, mut photos: Vec<usize>) {
        if op == Op::Convert {
            let all = photos.len();
            photos.retain(|i| self.cull.photos[*i].is_raw());
            if photos.is_empty() {
                return self.toast(if all == 1 { "This is not a RAW photo" } else { "None of these are RAW photos" });
            }
            self.convert.start(&photos, all - photos.len());
        }
        let page = &mut self.file_page;
        page.off.clear();
        if page.sent != photos {
            page.sent = photos;
            page.copy.trees.forget();
            page.moving.trees.forget();
            page.exporting.trees.forget();
            page.converting.trees.forget();
        }
        page.off_version += 1;
        page.once = Once::new();
        page.refresh();
        self.operations.refresh();
        self.jobs.results.clear();
        self.cull_page.zoom = None;
        self.pop = None;
        self.page = if op == Op::Convert { Page::Convert } else { Page::Files };
        self.open_file_tab(op);
    }

    fn open_file_tab(&mut self, op: Op) {
        let page = &mut self.file_page;
        page.op = op;
        page.typed.text.clear();
        page.keeping = None;
        page.rename.editor.start();
        self.jobs.results.remove(&op);
        self.pop = None;
        // older versions share that setting
        if matches!(op, Op::Copy | Op::Move | Op::Rename) {
            self.settings.more.last_page = op;
        }
    }

    /// The whole folder, from Home.
    pub fn open_file_operations(&mut self) {
        let photos = self.cull.live().collect();
        self.send_to(self.settings.more.last_page, photos);
    }

    pub fn leave_files(&mut self) {
        self.pop = None;
        if self.cull.is_empty() { self.go_home() } else { self.page = Page::Photos }
    }

    /// The part of the top bar that belongs to this page.
    pub fn files_title(&mut self, ui: &mut Ui) {
        if Btn::new("Photos").icon(Icon::Back).icon_size(15.0).height(34.0).tip("Back to Photos (Esc)").show(ui).clicked()
        {
            self.leave_files();
        }
        let (line, _) = ui.allocate_exact_size(vec2(9.0, 28.0), Sense::hover());
        let p = palette(ui.ctx());
        ui.painter().vline(line.center().x, line.y_range(), Stroke::new(1.0, p.line));
        let title = match self.file_page.op {
            Op::Convert => "UV/IR Convert",
            Op::Export => "Export",
            _ => "File Operations",
        };
        ui.label(RichText::new(title).font(heavy(18.0)));
        let folders: Vec<String> = self.places.iter().map(|p| p.path.display().to_string()).collect();
        let n = self.file_page.sent.iter().filter(|i| !self.cull.is_gone(**i)).count();
        let text = match n {
            0 => "No photos left here".to_owned(),
            n => format!("{} from {}", count(n, "photo"), folders.join(" + ")),
        };
        let text = theme::fit_text(ui.painter(), &text, regular(14.0), p.muted, ui.available_width().max(40.0));
        ui.label(text).on_hover_text(folders.join("\n"));
    }

    // ---- the page

    pub fn show_files(&mut self, ui: &mut Ui, area: Rect) {
        self.prepare_files(ui.ctx());
        let op = self.file_page.op;
        let width = self.settings.more.file_left.clamp(320.0, 560.0).min(area.width() * 0.5);
        let left = area.with_max_x(area.left() + width);
        let right = area.with_min_x(left.right() + 12.0);
        self.file_splitter(ui, Rect::from_min_max(left.right_top(), pos2(right.left(), area.bottom())), width);
        let p = palette(ui.ctx());
        ui.painter().rect_filled(left, 14, p.surface);
        ui.painter().rect_filled(right, 14, p.surface);
        let left = left.shrink2(vec2(10.0, 9.0));
        let right = right.shrink2(vec2(10.0, 10.0));

        let is_export = op == Op::Export;
        let tabs = left.with_max_y(left.top() + if is_export { 0.0 } else { theme::FIELD });
        if !is_export {
        theme::area(ui, tabs, theme::row_layout(), |ui| {
            let names = [(Op::Rename, "Rename"), (Op::Copy, "Copy"), (Op::Move, "Move"), (Op::Delete, "Delete")];
            let choices = names.map(|(op, name)| (op, Label::Text(name), ""));
            if let Some(op) = theme::wide_segment(ui, "file operation", op, &choices, &[]) {
                self.open_file_tab(op);
            }
        });
        }
        let op = self.file_page.op;
        let body = left.with_min_y(tabs.bottom() + if is_export { 0.0 } else { 10.0 });

        let job = self.job_of(op);
        let result = self.jobs.results.get(&op).cloned();
        if let Some((place, job)) = job {
            self.file_page.ended = None;
            self.job_box(ui, body, place, &job);
            self.job_list(ui, right, &job);
        } else if let Some(job) = result {
            // it goes once something on the page is changed
            let look = self.look_of(op);
            let ended = self.file_page.ended.get_or_insert_with(|| (job.number, look.clone()));
            if ended.0 != job.number {
                *ended = (job.number, look);
            } else if ended.1 != look {
                self.jobs.results.remove(&op);
                ui.ctx().request_repaint();
            }
            self.result_box(ui, body, &job);
            self.job_list(ui, right, &job);
        } else {
            match op {
                Op::Copy | Op::Move | Op::Export => self.going_page(ui, body, right, op),
                Op::Delete => self.purge_page(ui, body, right),
                _ => {
                    self.rename_panel(ui, body);
                    self.name_list(ui, right);
                }
            }
        }
    }

    /// The settings of a page, to notice when they change.
    fn look_of(&self, op: Op) -> String {
        let more = &self.settings.more;
        let page = &self.file_page;
        match op {
            Op::Copy => format!("{:?}", more.copy),
            Op::Move => format!("{:?}", more.moving),
            Op::Export => format!("{:?}", more.out.export),
            Op::Delete => format!("{:?}{}", page.purge, more.for_good),
            _ => String::new(),
        }
    }

    pub fn prepare_files(&mut self, ctx: &egui::Context) {
        let gone: HashSet<usize> = self.file_page.sent.iter().copied().filter(|i| self.cull.is_gone(*i)).collect();
        let page = &mut self.file_page;
        if !gone.is_empty() {
            page.sent.retain(|i| !gone.contains(i));
            page.off.retain(|i| !gone.contains(i));
            page.off_version += 1;
        }
        page.shelves.get_or_insert_with(|| Shelves::start(ctx)).update();
        let out = &self.settings.more.out;
        page.once.swap = (page.op == Op::Convert).then_some(out.colors.swap);
        let look = match page.op {
            Op::Convert => out.converting.look,
            Op::Export => out.export.look,
            _ => None,
        };
        page.once.format = look.map(|l| l.format);
        page.made = look.map(|look| look.format.ending());
        if let Some((place, picked)) = &page.picker {
            let place = *place;
            match picked.try_recv() {
                Ok(folder) => {
                    page.picker = None;
                    let to = &mut plan_of(&mut self.settings.more, page.op).to;
                    if let (Some(folder), Some(line)) = (folder, to.get_mut(place)) {
                        *line = folder.display().to_string();
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    log::write("ERROR the folder dialog failed");
                    page.picker = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(found) = page.looking.as_ref().and_then(|l| l.try_recv().ok()) {
            page.strays = found;
            page.looking = None;
        }
    }

    pub fn file_splitter(&mut self, ui: &mut Ui, rect: Rect, size: f32) {
        let id = Id::unique("file splitter");
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let p = palette(ui.ctx());
        let color = if response.hovered() || response.dragged() { p.accent } else { p.line };
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), vec2(4.0, 36.0)), 2, color);
        if response.drag_started() {
            ui.data_mut(|d| d.insert_temp(id, size));
        }
        if response.dragged() {
            let size = ui.data(|d| d.get_temp(id)).unwrap_or(size) + response.drag_delta().x;
            ui.data_mut(|d| d.insert_temp(id, size));
            self.settings.more.file_left = size.clamp(320.0, 560.0).round();
        }
        if response.double_clicked() {
            self.settings.more.file_left = FILE_LEFT;
        }
        response.on_hover_cursor(CursorIcon::ResizeHorizontal);
    }

    // ---- a job of the page, running, waiting or done

    fn job_box(&mut self, ui: &mut Ui, area: Rect, place: usize, job: &Arc<Job>) {
        let live = job.live();
        let is_running = live.is_running;
        let (done, all) = (live.record.done() + live.record.failed(), job.items.len());
        let share = live.share();
        let now = live.at.map(|n| live.record.lines[n].name.clone()).unwrap_or_default();
        drop(live);
        let name = job.op.name();
        ui.ctx().request_repaint_after(Duration::from_millis(200));
        theme::area(ui, area, crate::trees::top_down(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(6.0);
            let title = match is_running {
                true => format!("{} {done} of {}", job.op.doing(), count(all, job.unit())),
                false => App::waiting_words(place),
            };
            ui.label(RichText::new(title).font(bold(17.0)));
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
            crate::copied::bar_of(ui, bar, if is_running { share } else { 0.0 }, true);
            caption(
                ui,
                match (is_running, job.is_paused()) {
                    (false, _) => format!("{}. Starts by itself. Its settings are kept.", count(all, job.unit())),
                    (true, true) => "Paused.".to_owned(),
                    (true, false) => format!("{now}. Its settings are locked until it is done."),
                },
            );
            ui.add_space(6.0);
            let width = (ui.available_width() - 8.0) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if Btn::new("Show progress").width(width).show(ui).clicked() {
                    self.jobs.window.look_at(job.number);
                }
                let text = format!("New {}", name.to_lowercase());
                let tip = "This one goes on. The new one waits in the queue.";
                if Btn::new(&text).width(width).tip(tip).show(ui).clicked() {
                    self.jobs.freed.insert(job.number);
                }
            });
        });
    }

    fn result_box(&mut self, ui: &mut Ui, area: Rect, job: &Arc<Job>) {
        let p = palette(ui.ctx());
        let live = job.live();
        let record = live.record.clone();
        drop(live);
        let (done, failed) = (record.done(), record.failed());
        let left = record.lines.len() - done - failed;
        let part = job.items.first().map_or(Part::All, |i| i.part);
        let mut title = crate::jobs::done_words(job.op, done, part);
        if failed > 0 {
            title += &format!(", {failed} failed");
        }
        let mut notes = Vec::new();
        if left > 0 {
            let stayed = if left == 1 { "it was" } else { "they were" };
            notes.push(format!("Stopped. {} stayed as {stayed}", count(left, job.unit())));
        }
        if job.op.is_copying() && record.check && done > 0 && !record.is_local() {
            let text = if failed > 0 { "The other copies match their originals" } else { "Every copy matches its original" };
            notes.push(text.to_owned());
        }
        if failed > 0 && (job.op.is_copying() || job.op.is_making()) {
            notes.push("The originals of failed photos are untouched".to_owned());
        }
        if job.op.is_copying() && failed + left == 0 {
            let safe = self.safe_cards();
            if !safe.is_empty() {
                notes.push(format!("Every photo on {} is now copied and checked", safe.join(" and ")));
            }
        }
        theme::area(ui, area, crate::trees::top_down(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(6.0);
            let color = if failed > 0 { p.error } else { p.text };
            ui.label(RichText::new(title).font(bold(17.0)).color(color));
            if !notes.is_empty() {
                caption(ui, format!("{}.", notes.join(". ")));
            }
            ui.add_space(6.0);
            let width = ui.available_width();
            if !record.rest.is_empty() {
                let text = if left > 0 { "Do the rest" } else { "Try the failed again" };
                if Btn::new(text).width(width).show(ui).clicked() {
                    self.do_the_rest(&record);
                }
            }
            if job.op == Op::Rename && !self.operations.undo.is_empty() {
                if Btn::new("Undo the new names").width(width).show(ui).clicked() {
                    self.undo_rename();
                }
            }
            if let Some(to) = record.to.first().filter(|_| done > 0) {
                if Btn::new("Open folder").icon(Icon::Folder).icon_size(16.0).width(width).show(ui).clicked() {
                    crate::dialogs::open_file(to);
                }
            }
            if !self.file_page.sent.is_empty() {
                let text = format!("New {}", crate::jobs::page_of(job.op).name().to_lowercase());
                if Btn::new(&text).width(width).show(ui).clicked() {
                    self.jobs.results.remove(&crate::jobs::page_of(job.op));
                }
            }
            if Btn::new("Back to Photos").look(Look::Primary).height(40.0).width(width).show(ui).clicked() {
                self.leave_files();
            }
        });
    }

    /// The open cards whose photos are all copied and checked.
    fn safe_cards(&self) -> Vec<String> {
        let is_safe = |place: &&Arc<Place>| {
            let all = self.cull.live().map(|i| &self.cull.photos[i]).filter(|p| p.place.index == place.index);
            let tally = self.copies.tally(all);
            place.kind != Kind::Folder && tally.all > 0 && tally.checked == tally.all
        };
        self.places.iter().filter(is_safe).map(|p| p.name.clone()).collect()
    }

    // ---- copying and moving

    /// Works out where each photo goes, if something changed since.
    pub fn make_going(&mut self, op: Op) {
        let is_move = op == Op::Move;
        let plan = &*plan_of(&mut self.settings.more, op);
        let page = &mut self.file_page;
        let Some(shelves) = &mut page.shelves else { return };
        let side = match op {
            Op::Move => &mut page.moving,
            Op::Export => &mut page.exporting,
            Op::Convert => &mut page.converting,
            _ => &mut page.copy,
        };
        let numbers = [
            self.cull.version,
            self.stamp,
            page.off_version,
            self.copies.version,
            shelves.version,
            self.jobs.tasks.all().iter().map(|j| j.number).sum(),
        ];
        let made_for = MadeFor { numbers, clash: side.clash, plan: plan.clone(), swap: page.once.swap, format: page.once.format };
        if side.made_for.as_ref() == Some(&made_for) {
            return;
        }
        let photos = &self.cull.photos;
        let live: Vec<usize> = self.cull.live().collect();
        let mut open: HashMap<String, usize> = HashMap::new();
        for id in &live {
            let files = &photos[*id].files;
            open.extend([&files.main].into_iter().chain(&files.jpeg).map(|f| (key(f), *id)));
        }
        let reserved = self.jobs.tasks.reserved();
        let copies = &self.copies;
        let given = Given {
            photos,
            sent: &page.sent,
            open: &open,
            off: &page.off,
            clash: side.clash,
            once: page.once,
            reserved: &reserved,
            copy_of: &|photo| copies.copy_of(photo).map(Path::to_owned),
        };
        side.going = going::plan(plan, &given, is_move, shelves);
        side.trees.build(&side.going, is_move, op.is_making(), photos, &live, &self.places, &open, shelves);
        let roots: HashSet<PathBuf> = side.going.places.iter().flatten().map(|p| system::root(p)).collect();
        side.free = roots.into_iter().map(|root| (root.clone(), system::free_space(&root))).collect();
        side.made_for = Some(made_for);
    }

    pub fn going_page(&mut self, ui: &mut Ui, left: Rect, right: Rect, op: Op) {
        self.make_going(op);
        let is_move = op == Op::Move;
        let mut side = std::mem::take(self.file_page.side(op));
        self.going_panel(ui, left, op, &side);
        let title = right.with_max_y(right.top() + 26.0);
        let n = self.file_page.sent.len();
        let heading = match op {
            Op::Move => "What moves where",
            Op::Copy => "What goes where",
            _ => "What gets written",
        };
        page_title(ui, title, heading, &count(n, "photo"));
        let body = right.with_min_y(title.bottom() + 8.0);
        let mut tools = Tools { photos: &self.cull.photos, loader: &mut self.loader, places: &self.places };
        if op.is_making() {
            side.trees.show_new(ui, body, &mut tools);
        } else if side.trees.show(ui, body, is_move, &mut self.file_page.off, &mut tools) {
            self.file_page.off_version += 1;
        }
        *self.file_page.side(op) = side;
    }

    /// The page in the window of UV/IR Convert. Returns whether it is done.
    pub fn going_in_window(&mut self, ui: &mut Ui, left: Rect, right: Rect, op: Op) -> bool {
        self.going_page(ui, left, right, op);
        std::mem::take(&mut self.file_page.is_done)
    }

    pub fn plan(&mut self, op: Op) -> &mut Plan {
        plan_of(&mut self.settings.more, op)
    }

    /// Whether moving only gives the files another place on the same drive.
    fn is_local(&self, op: Op, going: &Going) -> bool {
        let photos: Vec<&Photo> = self.file_page.sent.iter().map(|i| &self.cull.photos[*i]).collect();
        op == Op::Move && going.places[0].as_ref().is_ok_and(|to| going::is_same_drive(&photos, to))
    }

    fn going_panel(&mut self, ui: &mut Ui, area: Rect, op: Op, side: &Side) {
        let p = palette(ui.ctx());
        let going = &side.going;
        let is_move = op == Op::Move;
        let is_local = going.places.first().is_some() && self.is_local(op, going);

        // the sum below: what goes, what stays out, and why nothing can start
        let goes: Vec<&going::Row> = going.rows.iter().filter(|r| r.goes()).collect();
        let camera = self.uses_camera(op);
        let bytes: u64 = match op.is_making() {
            true => goes.iter().map(|r| self.guess(op, r.photo, camera)).sum(),
            false => goes.iter().map(|r| self.cull.photos[r.photo].bytes).sum(),
        };
        let files: usize = goes.iter().map(|r| r.endings.len()).sum();
        let mut notes: Vec<Note> = Vec::new();
        let mut note = |on: bool, text: String, color| {
            if on {
                notes.push(Note(text, color));
            }
        };
        let is_ok = going.error.is_empty();
        note(files > goes.len(), format!("{files} files, with JPEG and .xmp"), p.muted);
        let before = going.leaves_out(Out::CopiedBefore);
        note(before > 0, format!("{before} copied before, left out"), p.muted);
        let same = going.leaves_out(Out::Same);
        note(same > 0, format!("{same} already there, left out"), p.muted);
        note(going.clashes() > 0 && is_ok, format!("{} already taken", count(going.clashes(), "name")), theme::LAMP);
        let mut is_full = false;
        for (root, free) in &side.free {
            let Some(free) = *free else { continue };
            let copies = going.places.iter().flatten().filter(|to| system::root(to) == *root).count() as u64;
            let name = tasks::drive_name(root);
            let is_short = !is_local && bytes * copies > free;
            is_full |= is_short;
            let free = facts::size(free);
            let text = if is_short { format!("Not enough space on {name}, {free} free") } else { format!("{free} free on {name}") };
            note(true, text, if is_short { p.error } else { p.muted });
        }
        if self.jobs.tasks.is_busy() {
            note(true, "Waits in the queue until the running job is done".to_owned(), p.muted);
        }
        if !is_ok {
            note(true, format!("{}.", going.error.trim_end_matches('.')), p.error);
        }
        let notes: Vec<_> = notes
            .into_iter()
            .map(|Note(text, color)| {
                let font = if color == p.muted { regular(12.5) } else { bold(12.5) };
                (ui.painter().layout(text, font, color, area.width()), color)
            })
            .collect();
        let height = 10.0 + 25.0 + notes.iter().map(|(g, _)| g.size().y + 2.0).sum::<f32>() + 8.0 + 40.0;
        let low = foot(ui, area, height);

        let body = area.with_max_y(low.top() - 10.0);
        let mut flow = ui.new_child(egui::UiBuilder::new().max_rect(body.expand2(vec2(4.0, 0.0))));
        flow.shrink_clip_rect(body.expand(4.0));
        ScrollArea::vertical().id_salt("going").auto_shrink(false).show(&mut flow, |ui| {
            let inner = egui::Frame::new().inner_margin(egui::Margin { left: 4, right: 4, top: 1, bottom: 6 });
            inner.show(ui, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing.y = 8.0;
                self.preset_bar(ui, op);
                if op.is_making() {
                    return self.export_rows(ui, op, going);
                }
                ui.add_space(2.0);
                theme::separator(ui);
                ui.add_space(2.0);
                self.place_lines(ui, op);
                ui.add_space(2.0);
                self.path_box(ui, op, going);
                ui.add_space(2.0);
                theme::separator(ui);
                ui.add_space(2.0);

                let is_copied = |i: &&usize| self.copies.copy_of(&self.cull.photos[**i]).is_some();
                let ticked = self.file_page.sent.iter().filter(|i| !self.file_page.off.contains(i));
                let is_none = ticked.clone().next().is_none();
                let copied = ticked.filter(is_copied).count();
                theme::small_switch(ui, &mut self.plan(op).skip_copied, "Skip already copied");
                caption(ui, match copied {
                    0 if is_none => "No photos ticked.".to_owned(),
                    0 => "None of these were copied before.".to_owned(),
                    1 => "1 photo here was copied before.".to_owned(),
                    n => format!("{n} photos here were copied before."),
                });
                let check = self.plan(op).check;
                ui.add_enabled_ui(!is_local, |ui| {
                    theme::small_switch(ui, &mut self.plan(op).check, "Verify copy");
                });
                let (text, warns) = match () {
                    _ if is_local => ("On the same drive nothing is copied, so there is nothing to check.", false),
                    _ if is_move && check => ("An original is deleted only after its copy matches.", false),
                    _ if is_move => ("Originals are deleted without comparing their copies first.", true),
                    _ => ("Reads each copy back and compares it with the original. Slower.", false),
                };
                ui.label(RichText::new(text).font(regular(12.5)).color(if warns { theme::LAMP } else { p.muted }));
            });
        });

        let about = if op.is_making() { "about " } else { "" };
        let sum = theme::layout_text(ui, format!("{}, {about}{}", count(goes.len(), "photo"), facts::size(bytes)), bold(17.0));
        ui.painter().galley(low.min, sum, p.text);
        let mut y = low.top() + 25.0;
        for (line, color) in notes {
            let step = line.size().y + 2.0;
            ui.painter().galley(pos2(low.left(), y), line, color);
            y += step;
        }
        let button = low.with_min_y(low.bottom() - 40.0);
        let is_looking = going.waits && is_ok;
        let in_window = self.file_page.window.is_some();
        let ready = in_window || !goes.is_empty() && is_ok && !is_full && !going.waits;
        let text = match () {
            _ if in_window => "Done".to_owned(),
            _ if is_looking => "Looking at the folders ...".to_owned(),
            _ => format!("{} {}", op.name(), count(goes.len(), "photo")),
        };
        theme::area(ui, button, theme::row_layout(), |ui| {
            let go = Btn::new(&text).look(Look::Primary).height(40.0).width(button.width());
            if ui.add_enabled_ui(ready, |ui| go.show(ui).clicked()).inner {
                if in_window {
                    self.file_page.is_done = true;
                } else if going.rows.iter().any(|r| r.asks) {
                    self.dialog = Some(Dialog::Clash);
                } else {
                    self.start_going(op, going);
                }
            }
        });
    }

    pub fn start_going(&mut self, op: Op, going: &Going) {
        let camera = self.uses_camera(op);
        let item = |row: &going::Row| {
            let item = Item { to: row.paths(), replace: row.replaces, ..self.item(row.photo) };
            // what new files are expected to have
            let bytes = if op.is_making() { self.guess(op, row.photo, camera) } else { item.bytes };
            Item { bytes, ..item }
        };
        let items: Vec<Item> = going.rows.iter().filter(|r| r.goes()).map(item).collect();
        let to = going.places.iter().flatten().cloned().collect();
        self.file_page.side(op).clash = None;
        let (recipe, at_once) = (self.recipe(op), self.at_once(op));
        let check = recipe.is_none() && self.plan(op).check;
        self.start_job(Order { op, check, items, to, recipe, at_once, ..Order::default() });
    }

    /// The folders to copy or move to.
    fn place_lines(&mut self, ui: &mut Ui, op: Op) {
        theme::title(ui, "To");
        let is_copy = op == Op::Copy;
        let plan = self.plan(op);
        if plan.to.is_empty() {
            plan.to.push(String::new());
        }
        let n = if is_copy { plan.to.len() } else { 1 };
        let (mut remove, mut add, mut browse) = (None, false, None);
        for (i, line) in plan.to.iter_mut().take(n).enumerate() {
            ui.push_id(("place", i), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let end = if is_copy { theme::FIELD + 7.0 } else { 0.0 };
                    let size = vec2(ui.available_width() - 87.0 - 7.0 - end, theme::FIELD);
                    let field = theme::text_field(ui, line, "Choose a folder", size);
                    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("Place {}", i + 1)));
                    if Btn::new("Browse...").height(theme::FIELD).width(87.0).show(ui).clicked() {
                        browse = Some(i);
                    }
                    if is_copy {
                        let square = |icon| Btn::new("").icon(icon).icon_size(15.0).height(theme::FIELD).width(theme::FIELD);
                        if i == 0 {
                            add = square(Icon::Plus).tip("Add another place").show(ui).clicked();
                        } else if square(Icon::Cross).tip("Remove this place").show(ui).clicked() {
                            remove = Some(i);
                        }
                    }
                });
            });
        }
        if let Some(i) = remove {
            plan.to.remove(i);
        }
        if add {
            plan.to.push(String::new());
        }
        if let Some(i) = browse {
            self.pick_place(ui.ctx(), op, i);
        }
    }

    pub fn pick_place(&mut self, ctx: &egui::Context, op: Op, place: usize) {
        if self.file_page.picker.is_some() {
            return;
        }
        let now = PathBuf::from(self.plan(op).to[place].trim());
        self.file_page.picker = Some((place, pick_folder(ctx, "Pick a folder", &now)));
    }

    /// Path and name with an example. A click opens the window to edit it.
    pub fn path_box(&mut self, ui: &mut Ui, op: Op, going: &Going) {
        let p = palette(ui.ctx());
        theme::title(ui, "Path and name");
        let plan = self.plan(op).clone();
        let page = &self.file_page;
        let photos = on(&page.sent, &page.off, &self.cull.photos);
        let about = page.about(&photos, &self.cull.photos, self.cull.version);
        let dead = names::dead_tokens(&plan.name, &photos, about.once);
        let top = ui.cursor().min;
        let width = ui.available_width();
        let back = ui.painter().add(egui::Shape::Noop);
        let height = NameField::show_fixed(ui, &plan.name, &about.ending(), &dead, top + vec2(10.0, 3.0), width - 46.0) + 6.0;
        let rect = Rect::from_min_size(top, vec2(width, height.max(theme::FIELD)));
        let response = ui.allocate_rect(rect, Sense::click());
        let is_bad = !dead.is_empty() || going.rows.iter().any(|r| r.asks && !r.clash);
        let color = match () {
            _ if is_bad => p.reject,
            _ if response.hovered() => p.muted,
            _ => p.line,
        };
        let shape = egui::epaint::RectShape::new(rect, 10, p.background, Stroke::new(1.0, color), StrokeKind::Inside);
        ui.painter().set(back, shape);
        let pencil = Rect::from_center_size(rect.right_center() - vec2(18.0, 0.0), Vec2::splat(15.0));
        Icon::Pencil.paint(ui.painter(), pencil, p.muted);
        theme::focus_ring(ui, &response, rect, 10);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Path and name"));
        if let Some(sample) = about.sample {
            let words = sample_path(ui, &plan.name, plan.letters, &plan, sample, &about, 13.0);
            ui.label(words);
        }
        if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Click to change").clicked() {
            let mut editor = NameEditor::new(true, &plan.name, plan.letters);
            editor.field.focus();
            self.file_page.naming = Some(Naming { editor, before: plan.name, letters: plan.letters });
            self.dialog = Some(Dialog::Name);
        }
    }

    // ---- presets of the page

    fn page_presets(&mut self, op: Op) -> (&mut Vec<PagePreset>, &mut String, &mut Plan) {
        let more = &mut self.settings.more;
        let out = &mut more.out;
        match op {
            Op::Move => (&mut more.move_presets, &mut more.move_preset, &mut more.moving),
            Op::Export => (&mut out.presets, &mut out.export_preset, &mut out.export),
            Op::Convert => (&mut out.presets, &mut out.convert_preset, &mut out.converting),
            _ => (&mut more.copy_presets, &mut more.copy_preset, &mut more.copy),
        }
    }

    pub fn preset_bar(&mut self, ui: &mut Ui, op: Op) {
        let p = palette(ui.ctx());
        let sent = on(&self.file_page.sent, &self.file_page.off, &self.cull.photos);
        let once = self.file_page.once;
        let more = &self.settings.more;
        let list = match op {
            Op::Move => &more.move_presets,
            Op::Export | Op::Convert => &more.out.presets,
            _ => &more.copy_presets,
        };
        let dead: Vec<String> =
            list.iter().map(|x| names::about_dead(&names::dead_tokens(&x.plan.name, &sent, once))).collect();
        let keeping = self.file_page.keeping.is_some();
        let (presets, now, plan) = self.page_presets(op);
        let at = presets.iter().position(|x| x.name == *now);
        let is_changed = at.is_some_and(|i| !presets[i].plan.is_same(plan));
        let (mut keep, mut manage) = (false, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = theme::FIELD;
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new("Preset").font(bold(14.0)));
            let can_keep = at.is_none() || is_changed;
            let width = ui.available_width() - 30.0 - 8.0 - if can_keep { 62.0 } else { 0.0 };
            let name = match at {
                Some(_) => format!("{now}{}", if is_changed { " *" } else { "" }),
                None if presets.is_empty() => "No presets yet".to_owned(),
                None => "No preset".to_owned(),
            };
            let (rect, button) = ui.allocate_exact_size(vec2(width, theme::FIELD), Sense::click());
            let is_dead = at.is_some_and(|i| !dead[i].is_empty());
            let color = if is_dead { p.reject } else { p.line };
            let fill = if button.hovered() { p.raised } else { p.background };
            ui.painter().rect(rect, 9, fill, Stroke::new(1.0, color), StrokeKind::Inside);
            let color = if is_dead { p.error } else { p.text };
            let text = theme::fit_text(ui.painter(), &name, regular(13.0), color, width - 40.0);
            ui.painter().galley(rect.left_center() + vec2(10.0, -text.size().y / 2.0), text, color);
            let arrow = Rect::from_center_size(rect.right_center() - vec2(17.0, 0.0), Vec2::splat(13.0));
            Icon::Down.paint(ui.painter(), arrow, p.muted);
            theme::focus_ring(ui, &button, rect, 9);
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Preset"));
            let mut entries = vec![(if presets.is_empty() { "No presets yet" } else { "No preset" }.to_owned(), at.is_none())];
            entries.extend(presets.iter().enumerate().map(|(i, x)| (x.name.clone(), at == Some(i))));
            let bad: Vec<String> = std::iter::once(String::new()).chain(dead).collect();
            match theme::menu_with(&button, "", &entries, &bad) {
                Some(0) => now.clear(),
                Some(i) => {
                    *now = presets[i - 1].name.clone();
                    *plan = presets[i - 1].plan.clone();
                }
                None => {}
            }
            if can_keep {
                let tip = "Save all settings of this page as a new preset";
                keep = Btn::new("Save").height(theme::FIELD).width(54.0).tip(tip).show(ui).clicked();
            }
            manage = theme::icon_button_with(ui, Icon::Dots, "Manage presets", 30.0, false, false).clicked();
        });
        if let Some(at) = at.filter(|_| is_changed) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let tip = "Replace the preset's settings with the current ones";
                if Btn::new("Update preset").small().tip(tip).show(ui).clicked() {
                    presets[at].plan = plan.clone();
                }
                let tip = "Undo the changes since the preset was chosen";
                if Btn::new("Back to preset").small().tip(tip).show(ui).clicked() {
                    *plan = presets[at].plan.clone();
                }
            });
        }
        if keep {
            self.file_page.keeping = if keeping { None } else { Some(String::new()) };
        }
        if manage {
            self.file_page.gone = None;
            self.dialog = Some(Dialog::Presets);
        }
        self.keep_line(ui, op, keep && !keeping);
    }

    /// The line that asks for the name of a new preset.
    fn keep_line(&mut self, ui: &mut Ui, op: Op, is_new: bool) {
        let Some(mut name) = self.file_page.keeping.take() else { return };
        let mut save = false;
        ui.horizontal(|ui| {
            let size = vec2(ui.available_width() - 62.0, theme::FIELD);
            let field = theme::text_field(ui, &mut name, "Name of the new preset", size);
            if is_new {
                field.request_focus();
            }
            save = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            save |= Btn::new("Save").height(theme::FIELD).width(54.0).show(ui).clicked();
        });
        let cancel = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if save && !name.trim().is_empty() {
            self.keep_preset(op, name.trim());
        } else if !cancel {
            self.file_page.keeping = Some(name);
        }
    }

    fn keep_preset(&mut self, op: Op, name: &str) {
        let (presets, now, plan) = self.page_presets(op);
        let name = free_name(presets, name, None);
        presets.push(PagePreset { name: name.clone(), plan: plan.clone() });
        *now = name;
    }

    /// The window that manages the presets. Returns whether to close it.
    pub fn presets_dialog(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui.ctx());
        let op = self.file_page.op;
        let close = window_title(ui, &if op.is_making() { "Presets for Export and UV/IR Convert".to_owned() } else { format!("Presets for {}", op.name()) });
        let sent = on(&self.file_page.sent, &self.file_page.off, &self.cull.photos);
        let once = self.file_page.once;
        let more = &self.settings.more;
        let list = match op {
            Op::Move => &more.move_presets,
            Op::Export | Op::Convert => &more.out.presets,
            _ => &more.copy_presets,
        };
        let dead: Vec<String> =
            list.iter().map(|x| names::about_dead(&names::dead_tokens(&x.plan.name, &sent, once))).collect();
        let mut dragged = self.file_page.dragged;
        let mut gone = None;
        let (presets, now, plan) = self.page_presets(op);
        let mut swap = None;
        let mut act: Option<(usize, u8)> = None;
        let height = (ui.ctx().content_rect().height() - 300.0).clamp(120.0, 420.0);
        ScrollArea::vertical().id_salt("page presets").max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for i in 0..presets.len() {
                let is_now = presets[i].name == *now;
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
                let stroke = Stroke::new(1.0, if !dead[i].is_empty() { p.reject } else if is_now { p.accent } else { p.line });
                let fill = if dragged == Some(i) { p.raised } else { p.background };
                ui.painter().rect(rect, 10, fill, stroke, StrokeKind::Inside);
                let grip = Rect::from_min_size(rect.min, vec2(30.0, rect.height()));
                let drag = ui.interact(grip, ui.scope_id().with(("grip", i)), Sense::click_and_drag());
                for (x, y) in (0..6).map(|n| ((n % 2) as f32 * 5.0 - 2.5, (n / 2) as f32 * 5.0 - 5.0)) {
                    ui.painter().circle_filled(grip.center() + vec2(x, y), 1.4, p.muted);
                }
                theme::focus_ring(ui, &drag, grip.shrink(4.0), 6);
                if drag.drag_started() {
                    dragged = Some(i);
                }
                if drag.has_focus() {
                    let (up, down) = ui.input(|k| (k.key_pressed(egui::Key::ArrowUp), k.key_pressed(egui::Key::ArrowDown)));
                    if up && i > 0 {
                        swap = Some((i, i - 1));
                    } else if down && i + 1 < presets.len() {
                        swap = Some((i, i + 1));
                    }
                }
                if let Some(from) = dragged.filter(|from| *from != i)
                    && let Some(at) = ui.input(|k| k.pointer.interact_pos())
                    && (rect.top()..rect.bottom()).contains(&at.y)
                    && (at.y > rect.center().y) == (i > from)
                {
                    swap = Some((from, i));
                }
                drag.on_hover_cursor(CursorIcon::Grab).on_hover_text("Drag to move. The Up and Down keys also work.");
                let is_changed = is_now && !presets[i].plan.is_same(plan);
                let buttons = if is_changed { 150.0 } else { 76.0 };
                let middle = Rect::from_min_max(pos2(grip.right(), rect.top() + 6.0), rect.max - vec2(buttons + 8.0, 6.0));
                theme::area(ui, middle, crate::trees::top_down(), |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let id = ui.scope_id().with(("preset name", i));
                    let mut name = ui.data(|d| d.get_temp::<String>(id)).unwrap_or(presets[i].name.clone());
                    let field = theme::text_field(ui, &mut name, "Name", vec2(middle.width(), 28.0));
                    if field.has_focus() {
                        ui.data_mut(|d| d.insert_temp(id, name));
                    } else if field.lost_focus() {
                        ui.data_mut(|d| d.remove::<String>(id));
                        let name = name.trim();
                        if !name.is_empty() && name != presets[i].name {
                            let name = free_name(presets, name, Some(i));
                            if is_now {
                                *now = name.clone();
                            }
                            presets[i].name = name;
                        }
                    }
                    let (text, color) = match dead[i].as_str() {
                        "" => (presets[i].plan.in_words(), p.muted),
                        why => (why.to_owned(), p.error),
                    };
                    let line = theme::fit_text(ui.painter(), &text, regular(12.5), color, middle.width());
                    ui.label(line).on_hover_text(presets[i].plan.in_words());
                });
                let right = Rect::from_min_max(pos2(rect.right() - buttons - 6.0, rect.top()), rect.max - vec2(6.0, 0.0));
                theme::area(ui, right, theme::row_layout_right(), |ui| {
                    ui.push_id(("preset", i), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if theme::icon_button_with(ui, Icon::Bin, "Delete", 32.0, false, false).clicked() {
                            act = Some((i, 0));
                        }
                        if theme::icon_button_with(ui, Icon::Copy, "Duplicate", 32.0, false, false).clicked() {
                            act = Some((i, 1));
                        }
                        let tip = "Replace its settings with the current ones";
                        if is_changed && Btn::new("Update").small().tip(tip).show(ui).clicked() {
                            act = Some((i, 2));
                        }
                    });
                });
            }
            if presets.is_empty() {
                ui.label(RichText::new("No presets yet").weak());
            }
        });
        if let Some((from, to)) = swap {
            let preset = presets.remove(from);
            presets.insert(to, preset);
            if dragged.is_some() {
                dragged = Some(to);
            }
        }
        match act {
            Some((i, 0)) => gone = Some((presets.remove(i), i)),
            Some((i, 1)) => {
                let name = free_name(presets, &format!("{} copy", presets[i].name), None);
                let copy = PagePreset { name, plan: presets[i].plan.clone() };
                presets.insert(i + 1, copy);
            }
            Some((i, _)) => presets[i].plan = plan.clone(),
            None => {}
        }
        if ui.input(|i| !i.pointer.any_down()) {
            dragged = None;
        }
        self.file_page.dragged = dragged;
        if gone.is_some() {
            self.file_page.gone = gone;
        }
        if let Some((gone, _)) = &self.file_page.gone {
            let text = format!("{} was deleted", gone.name);
            if undo_line(ui, &text)
                && let Some((mut gone, at)) = self.file_page.gone.take()
            {
                let presets = self.page_presets(op).0;
                gone.name = free_name(presets, &gone.name, None);
                presets.insert(at.min(presets.len()), gone);
            }
        }
        ui.add_space(6.0);
        let text = "Save the current settings as a new preset";
        if Btn::new(text).icon(Icon::Plus).icon_size(15.0).width(ui.available_width()).show(ui).clicked() {
            self.keep_preset(op, "New preset");
        }
        close
    }

    // ---- the window for path and name

    /// Returns whether to close it.
    pub fn name_dialog(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui.ctx());
        let op = self.file_page.op;
        let mut close = window_title(ui, "Path and name");
        let Some(mut naming) = self.file_page.naming.take() else { return true };
        let page = &self.file_page;
        let photos = on(&page.sent, &page.off, &self.cull.photos);
        let about = page.about(&photos, &self.cull.photos, self.cull.version);
        let plan = plan_of(&mut self.settings.more, op).clone();
        let pieces = naming.editor.field.pieces();
        let letters = naming.editor.letters;
        let dead = names::about_dead(&names::dead_tokens(&pieces, &photos, about.once));
        let problem = about.sample.and_then(|(id, photo, n)| {
            names::target(&pieces, letters, id, photo, n, about.once).problem
        });
        let hollow = names::hollow(&pieces).map(str::to_owned);
        let problem = if dead.is_empty() { hollow.or(problem) } else { Some(dead) };

        let frame = egui::Frame::new().fill(p.background).corner_radius(11).inner_margin(egui::Margin::symmetric(13, 9));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = about.sample.map_or("", |(_, photo, _)| photo.name.as_str());
            caption(ui, format!("{name} goes to"));
            if let Some(sample) = about.sample {
                ui.label(sample_path(ui, &pieces, letters, &plan, sample, &about, 15.0));
            }
            if let Some(problem) = &problem {
                let text = format!("{}.", problem.trim_end_matches('.'));
                ui.label(RichText::new(text).font(regular(13.0)).color(p.error));
            } else {
                let is_short = |(n, (id, photo)): &(usize, &(usize, &Photo))| {
                    names::target(&pieces, letters, *id, photo, *n, about.once).is_short
                };
                let short = if names::has_folders(&pieces) { photos.iter().enumerate().filter(is_short).count() } else { 0 };
                if short > 0 {
                    let (has, them) = if short == 1 { ("has", "it") } else { ("have", "them") };
                    let n = count(short, "photo");
                    caption(ui, format!("{n} {has} no value for one of the folders. That folder is left out for {them}."));
                }
            }
        });
        ui.add_space(6.0);

        let height = (ui.ctx().content_rect().height() - 330.0).clamp(280.0, 440.0);
        let (body, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let left = body.with_max_x(body.left() + body.width() * 0.36);
        let right = body.with_min_x(left.right() + 37.0);
        ui.painter().vline(left.right() + 18.0, body.y_range(), Stroke::new(1.0, p.line));
        let more = &mut self.settings.more;
        theme::area(ui, left, crate::trees::top_down(), |ui| {
            ui.push_id("name presets", |ui| naming.editor.show_presets(ui, &about, more, height));
        });
        theme::area(ui, right, crate::trees::top_down(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let is_bad = problem.is_some();
            naming.editor.show_field(ui, &about, "Path and name", "Type text, or add tokens", is_bad);
            close |= naming.editor.field.is_entered;
            caption(ui, &system::shown("A \\ makes a folder. A folder is left out for photos that have no value for it."));
            let list = right.bottom() - ui.cursor().top() - theme::FIELD - 10.0;
            naming.editor.show_tokens(ui, &about, more, list.max(120.0));
            naming.editor.show_letters(ui);
        });
        ui.add_space(8.0);
        let is_same = naming.editor.is_same(&naming.before, naming.letters);
        ui.horizontal(|ui| {
            if !is_same && Btn::new("Undo changes").show(ui).clicked() {
                naming.editor.field.set(&naming.before);
                naming.editor.letters = naming.letters;
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                close |= Btn::new("Done").look(Look::Primary).show(ui).clicked();
            });
        });
        // the page behind changes at once
        let (pieces, letters) = (naming.editor.field.pieces(), naming.editor.letters);
        let plan = self.plan(op);
        (plan.name, plan.letters) = (pieces, letters);
        self.file_page.naming = Some(naming);
        close
    }

    // ---- names that are taken

    /// Asks what to do with taken names. Returns whether to close.
    pub fn clash_dialog(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui.ctx());
        let op = self.file_page.op;
        if !is_page(op) {
            return true;
        }
        self.make_going(op);
        let side = std::mem::take(self.file_page.side(op));
        let going = &side.going;
        let taken: Vec<&going::Row> = going.rows.iter().filter(|r| r.clash).collect();
        let is_one = taken.len() == 1;
        let done = match op {
            Op::Move => "moved",
            Op::Export => "exported",
            Op::Convert => "converted",
            _ => "copied",
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            Icon::Warning.paint(ui.painter(), icon, theme::LAMP);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let title = if is_one { "1 name is already taken".into() } else { format!("{} names are already taken", taken.len()) };
                ui.label(RichText::new(title).font(heavy(21.0)));
                let what = if is_one { "this photo" } else { "these photos" };
                caption(ui, format!("Nothing is {done} yet. What should happen to {what}?"));
            });
        });
        ui.add_space(8.0);
        let mut choice = None;
        let boxes = [
            (Clash::Number, "Add a number", "_1, _2 and so on"),
            (Clash::Card, "Add the card's name", "After the photo's name"),
            (Clash::LeaveOut, "Leave out", if op.is_making() { "No file is made" } else { "These photos stay as they are" }),
            (Clash::Replace, "Replace", "The file there is lost"),
        ];
        // new files have no card
        let boxes: Vec<_> = boxes.into_iter().filter(|b| !op.is_making() || b.0 != Clash::Card).collect();
        let in_row = if op.is_making() { 3 } else { 2 };
        let width = (ui.available_width() - 8.0 * (in_row - 1) as f32) / in_row as f32;
        for pair in boxes.chunks(in_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (clash, title, about) in pair {
                    let is_off = *clash == Clash::Replace && going.is_own;
                    let is_on = side.clash == Some(*clash);
                    let sense = if is_off { Sense::hover() } else { Sense::click() };
                    let (rect, response) = ui.allocate_exact_size(vec2(width, 54.0), sense);
                    let fill = if is_on || (response.hovered() && !is_off) { p.raised } else { p.background };
                    let stroke = if is_on { Stroke::new(2.0, p.pick) } else { Stroke::new(1.0, p.line) };
                    ui.painter().rect(rect, 10, fill, stroke, StrokeKind::Inside);
                    let fade = if is_off { 0.45 } else { 1.0 };
                    let at = rect.left_center() + vec2(14.0, 0.0);
                    let paint = |y: f32, text: &str, font, color: egui::Color32| {
                        let color = color.gamma_multiply(fade);
                        ui.painter().text(at + vec2(0.0, y), Align2::LEFT_CENTER, text, font, color);
                    };
                    paint(-10.0, title, bold(14.0), p.text);
                    paint(9.0, about, regular(12.5), p.muted);
                    theme::focus_ring(ui, &response, rect, 10);
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, !is_off, is_on, *title));
                    if response.clicked() {
                        choice = Some(*clash);
                    }
                    if is_off {
                        let why = "Two of these photos want the same name, or it belongs to a photo that is open";
                        response.on_hover_text(why);
                    }
                }
            });
        }
        ui.add_space(6.0);

        const LINE: f32 = 38.0;
        let height = (taken.len() as f32 * LINE).min(228.0) + 8.0;
        let (list, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(list, 10, p.background);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink(4.0)));
        child.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().id_salt("taken").auto_shrink(false).show_rows(&mut child, LINE, taken.len(), |ui, range| {
            for row in &taken[range] {
                let photo = &self.cull.photos[row.photo];
                let (rect, _) = ui.allocate_exact_size(vec2(list.width() - 16.0, LINE), Sense::hover());
                let thumb = Rect::from_center_size(rect.left_center() + vec2(29.0, 0.0), vec2(44.0, 29.0));
                self.loader.want(row.photo, photo, Size::Small, 2);
                cards::paint_cover(ui.painter(), &mut self.loader, row.photo, photo, thumb, 4.into());
                badge_on(ui, &self.places, photo, thumb);
                let half = rect.width() * 0.56;
                let name = theme::layout_text(ui, &photo.name, bold(13.0));
                let x = thumb.right() + 10.0;
                let after = x + name.size().x + 8.0;
                ui.painter().galley(pos2(x, rect.center().y - name.size().y / 2.0), name, p.text);
                let to = row.to.iter().flatten().next().map(|t| format!("to {}", t.display())).unwrap_or_default();
                let to = theme::fit_text(ui.painter(), &to, regular(12.5), p.muted, (rect.left() + half - after).max(0.0));
                ui.painter().galley(pos2(after, rect.center().y - to.size().y / 2.0), to, p.muted);
                let arrow = Rect::from_center_size(pos2(rect.left() + half + 14.0, rect.center().y), Vec2::splat(14.0));
                Icon::Arrow.paint(ui.painter(), arrow, p.muted);
                let (text, color) = match () {
                    _ if row.asks => ("Name taken".to_owned(), theme::LAMP),
                    _ if row.out.is_some() => ("Left out".to_owned(), p.muted),
                    _ if row.replaces => ("Replaces the one there".to_owned(), p.text),
                    _ => (row.name(), p.text),
                };
                let x = arrow.right() + 12.0;
                let text = theme::fit_text(ui.painter(), &text, regular(13.0), color, rect.right() - x - 6.0);
                ui.painter().galley(pos2(x, rect.center().y - text.size().y / 2.0), text, color);
            }
        });
        ui.add_space(10.0);
        let goes = going.rows.iter().filter(|r| r.goes()).count();
        let asks = going.rows.iter().any(|r| r.asks);
        let (mut close, mut go) = (false, false);
        theme::area_here(ui, 38.0, theme::row_layout_right(), |ui| {
            let text = match goes {
                0 => "Nothing left to do".to_owned(),
                n => format!("{} {}", op.name(), count(n, "photo")),
            };
            let ready = side.clash.is_some() && !asks && goes > 0 && going.error.is_empty() && !going.waits;
            go = ui.add_enabled_ui(ready, |ui| Btn::new(&text).look(Look::Primary).show(ui).clicked()).inner;
            close = Btn::new("Cancel").show(ui).clicked();
            if side.clash.is_none() {
                caption(ui, "Choose one first");
            }
        });
        let going = go.then(|| going.clone());
        *self.file_page.side(op) = side;
        if choice.is_some() {
            self.file_page.side(op).clash = choice;
        }
        if let Some(going) = going {
            self.start_going(op, &going);
        }
        close | go
    }

    /// After a window of the page was closed.
    pub fn close_file_dialogs(&mut self) {
        self.file_page.copy.clash = None;
        self.file_page.moving.clash = None;
        self.file_page.exporting.clash = None;
        self.file_page.converting.clash = None;
        self.file_page.naming = None;
        self.file_page.gone = None;
    }

    // ---- deleting

    /// The photos of the page that a kind stands for, also those without tick.
    fn purged(&self, purge: Purge) -> Vec<usize> {
        let fits = |i: &usize| purge.fits(&self.cull.photos[*i]) && !self.jobs.is_leaving(*i);
        self.file_page.sent.iter().copied().filter(fits).collect()
    }

    fn look_for_strays(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.file_page.has_looked, true) {
            return;
        }
        let folders: Vec<PathBuf> = self.places.iter().map(|p| p.path.clone()).collect();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            _ = tx.send(find_strays(&folders));
            ctx.request_repaint();
        });
        self.file_page.looking = Some(rx);
    }

    fn look_for_bins(&mut self) {
        let page = &mut self.file_page;
        let now = (page.off_version, self.stamp, page.sent.len());
        if page.no_bin_for == Some(now) {
            return;
        }
        let roots: HashSet<PathBuf> = match page.sent.is_empty() {
            true => self.places.iter().map(|p| system::root(&p.path)).collect(),
            false => page.sent.iter().map(|i| system::root(&self.cull.photos[*i].files.main)).collect(),
        };
        page.no_bin = roots.into_iter().filter(|root| !system::has_bin(root)).collect();
        page.no_bin.sort();
        page.no_bin_for = Some(now);
    }

    fn purge_page(&mut self, ui: &mut Ui, left: Rect, right: Rect) {
        self.look_for_strays(ui.ctx());
        self.look_for_bins();
        if self.operations.is_stale {
            let sent = self.file_page.sent.clone();
            self.look_up_files(&sent);
        }
        let purge = self.file_page.purge;
        let all = self.purged(purge);
        self.purge_panel(ui, left, &all);
        self.purge_list(ui, right, &all);
    }

    fn purge_panel(&mut self, ui: &mut Ui, area: Rect, all: &[usize]) {
        let p = palette(ui.ctx());
        let purge = self.file_page.purge;
        let (_, _, _, word) = purge.about();
        let part = purge.part();
        let picked: Vec<usize> = all.iter().copied().filter(|i| !self.file_page.off.contains(i)).collect();
        let strays: Vec<Stray> = match purge {
            Purge::Strays => {
                let is_on = |s: &&Stray| !self.file_page.strays_off.contains(&s.path);
                self.file_page.strays.iter().filter(is_on).cloned().collect()
            }
            _ => Vec::new(),
        };
        let n = picked.len() + strays.len();
        let no_bin = self.file_page.no_bin.clone();
        let for_good = self.settings.more.for_good || !no_bin.is_empty();

        // the sum, and what to know before
        let bytes: u64 = picked.iter().map(|i| bytes_of(&self.cull.photos[*i], part)).sum::<u64>()
            + strays.iter().map(|s| s.size).sum::<u64>();
        let unit = tasks::unit(part);
        let title = if part == Part::Stray { count(n, unit) } else { format!("{}, {}", count(n, unit), facts::size(bytes)) };
        let mut notes: Vec<(String, egui::Color32)> = Vec::new();
        if part == Part::All {
            let files: usize = picked.iter().map(|i| self.operations.files_of(&self.cull.photos[*i]).len()).sum();
            if files > n {
                notes.push((format!("{files} files, with JPEG and .xmp"), p.muted));
            }
            let twins = picked.iter().filter(|i| self.cull.photos[**i].has_twin).count();
            if twins > 0 && self.settings.more.twins_once {
                notes.push((format!("{twins} also on another card, that copy stays"), p.muted));
            }
        }
        let never = |i: &&usize| {
            let photo = &self.cull.photos[**i];
            photo.place.kind != Kind::Folder && self.copies.copy_of(photo).is_none()
        };
        let never = picked.iter().filter(never).count();
        if never > 0 {
            let was = if never == 1 { "was" } else { "were" };
            notes.push((format!("{} {was} never copied to this PC by NIPP", count(never, "photo")), theme::LAMP));
        }
        if self.jobs.tasks.is_busy() {
            notes.push(("Waits in the queue until the running job is done".to_owned(), p.muted));
        }
        let mut warning = Vec::new();
        if for_good {
            let wrap = |text: &str, font| ui.painter().layout(text.to_owned(), font, p.text, area.width() - 67.0);
            warning.push(wrap("This is permanent.", bold(15.0)));
            if part == Part::All && n > 0 && n == self.cull.count() {
                warning.push(wrap("This is every photo that is open.", regular(13.0)));
            }
        }
        let red = if for_good { warning.iter().map(|g| g.size().y + 1.0).sum::<f32>() + 22.0 } else { 0.0 };
        let typing = if for_good { red + 8.0 + 20.0 + 4.0 + 42.0 + 8.0 } else { 0.0 };
        let height = 10.0 + 25.0 + notes.len() as f32 * 18.0 + 6.0 + typing + 40.0;
        let low = foot(ui, area, height);

        let body = area.with_max_y(low.top() - 10.0);
        let mut flow = ui.new_child(egui::UiBuilder::new().max_rect(body.expand2(vec2(4.0, 0.0))));
        flow.shrink_clip_rect(body.expand(4.0));
        ScrollArea::vertical().id_salt("purge").auto_shrink(false).show(&mut flow, |ui| {
            let inner = egui::Frame::new().inner_margin(egui::Margin { left: 4, right: 4, top: 1, bottom: 6 });
            inner.show(ui, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing.y = 6.0;
                for kind in Purge::ALL {
                    let n = match kind {
                        Purge::Strays => {
                            let page = &self.file_page;
                            page.strays.iter().filter(|s| !page.strays_off.contains(&s.path)).count()
                        }
                        kind => self.purged(kind).iter().filter(|i| !self.file_page.off.contains(i)).count(),
                    };
                    let (icon, name, about, _) = kind.about();
                    let about = if kind == purge { about } else { "" };
                    if kind_button(ui, icon, name, about, n, kind == purge) && kind != purge {
                        self.file_page.purge = kind;
                        self.file_page.typed.text.clear();
                    }
                }
                ui.add_space(6.0);
                theme::title(ui, "To");
                let choices = [(false, Label::Text(system::BIN), ""), (true, Label::Text("For good"), "")];
                let off: &[bool] = if no_bin.is_empty() { &[] } else { &[false] };
                if let Some(for_good) = theme::wide_segment(ui, "to", for_good, &choices, off) {
                    self.settings.more.for_good = for_good;
                    self.file_page.typed.text.clear();
                }
                let drives: Vec<String> = no_bin.iter().map(|d| tasks::drive_name(d)).collect();
                let drives = drives.join(" and ");
                match (no_bin.len(), for_good) {
                    (0, false) => _ = caption(ui, format!("You can restore them from the {}.", system::BIN)),
                    (0, true) => {}
                    (1, _) => _ = caption(ui, format!("{drives} is a card or stick. Those have no {}.", system::BIN)),
                    _ => _ = caption(ui, format!("{drives} are cards or sticks. Those have no {}.", system::BIN)),
                }
            });
        });

        let sum = theme::layout_text(ui, title, bold(17.0));
        ui.painter().galley(low.min, sum, p.text);
        for (i, (text, color)) in notes.iter().enumerate() {
            let at = pos2(low.left(), low.top() + 25.0 + i as f32 * 18.0);
            let font = if *color == p.muted { regular(12.5) } else { bold(12.5) };
            let text = theme::fit_text(ui.painter(), text, font, *color, low.width());
            ui.painter().galley(at, text, *color);
        }
        let rest = low.with_min_y(low.bottom() - 40.0 - typing);
        let mut go = false;
        theme::area(ui, rest, crate::trees::top_down(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let mut is_sure = n > 0;
            let mut entered = false;
            if for_good {
                permanent(ui, warning, red);
                (entered, is_sure) = self.file_page.typed.show(ui, &format!("delete {word}"), n > 0);
            }
            let text = match for_good {
                true => format!("Delete {}", count(n, unit)),
                false => format!("Move {} to the {}", count(n, unit), system::BIN),
            };
            let look = if for_good { Look::Danger } else { Look::Primary };
            let button = Btn::new(&text).look(look).height(40.0).width(low.width());
            go = ui.add_enabled_ui(is_sure, |ui| button.show(ui).clicked()).inner || (entered && is_sure);
        });
        if go {
            self.file_page.typed.text.clear();
            let of_photo = |i: &usize| {
                let bytes = bytes_of(&self.cull.photos[*i], part);
                Item { part, bytes, ..self.item(*i) }
            };
            let of_stray = |s: &Stray| Item {
                files: PhotoFiles { main: s.path.clone(), jpeg: None },
                name: file_name(&s.path),
                bytes: s.size,
                part,
                ..Item::default()
            };
            let items = picked.iter().map(of_photo).chain(strays.iter().map(of_stray)).collect();
            self.start_job(Order { op: Op::Delete, for_good, items, ..Order::default() });
        }
    }

    fn purge_list(&mut self, ui: &mut Ui, area: Rect, all: &[usize]) {
        let p = palette(ui.ctx());
        let purge = self.file_page.purge;
        let is_strays = purge == Purge::Strays;
        let n = if is_strays { self.file_page.strays.len() } else { all.len() };
        let title = area.with_max_y(area.top() + 26.0);
        let about = if n == 0 { String::new() } else { count(n, if is_strays { "file" } else { "photo" }) };
        page_title(ui, title, "What gets deleted", &about);
        let head = Rect::from_min_size(title.left_bottom() + vec2(0.0, 4.0), vec2(area.width(), 26.0));
        let list = area.with_min_y(head.bottom() + 4.0);
        ui.painter().rect_filled(list, 10, p.background);
        if n == 0 {
            let text = match () {
                _ if is_strays && self.file_page.looking.is_some() => "Looking for .xmp files ...",
                _ if is_strays => "No leftover .xmp files",
                _ if self.file_page.sent.is_empty() => "No photos left here",
                _ => "None of the photos sent here",
            };
            nothing(ui, list, text);
            return;
        }

        // all or none
        let off = match is_strays {
            true => self.file_page.strays.iter().filter(|s| self.file_page.strays_off.contains(&s.path)).count(),
            false => all.iter().filter(|i| self.file_page.off.contains(i)).count(),
        };
        let at = pos2(head.left() + 21.0, head.center().y);
        let hit = ui.interact(head.with_max_x(head.left() + 90.0), ui.scope_id().with("all"), Sense::click());
        let state = if off == 0 { Some(true) } else if off == n { Some(false) } else { None };
        theme::paint_tick(ui.painter(), at, state);
        let text = if off == 0 { "All".to_owned() } else { format!("{} of {n}", n - off) };
        ui.painter().text(at + vec2(18.0, 0.0), Align2::LEFT_CENTER, text, regular(13.0), p.muted);
        theme::focus_ring(ui, &hit, Rect::from_center_size(at, Vec2::splat(18.0)), 4);
        if hit.clicked() {
            let page = &mut self.file_page;
            match (is_strays, off == 0) {
                (true, true) => page.strays_off = page.strays.iter().map(|s| s.path.clone()).collect(),
                (true, false) => page.strays_off.clear(),
                (false, true) => page.off.extend(all),
                (false, false) => all.iter().for_each(|i| _ = page.off.remove(i)),
            }
            page.off_version += 1;
        }

        let mut flip = None;
        rows(ui, list, n, |ui, row, rect| {
            let response = ui.interact(rect, ui.scope_id().with(("purge", row)), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, 4, p.raised.gamma_multiply(0.5));
            }
            if response.clicked() {
                flip = Some(row);
            }
            let at = |x: f32| pos2(rect.left() + x, rect.center().y);
            let thumb = Rect::from_center_size(at(41.0 + 27.0), vec2(54.0, 36.0));
            let (is_on, name, more, folder, size) = if is_strays {
                let stray = &self.file_page.strays[row];
                Icon::DeleteXmp.paint(ui.painter(), Rect::from_center_size(thumb.center(), Vec2::splat(22.0)), p.muted);
                let folder = stray.path.parent().map(|f| f.display().to_string()).unwrap_or_default();
                let is_on = !self.file_page.strays_off.contains(&stray.path);
                (is_on, file_name(&stray.path), String::new(), folder, stray.size)
            } else {
                let id = all[row];
                let photo = &self.cull.photos[id];
                self.loader.want(id, photo, Size::Small, 2);
                cards::paint_cover(ui.painter(), &mut self.loader, id, photo, thumb, 5.into());
                badge_on(ui, &self.places, photo, thumb);
                let mut files = self.operations.files_of(photo);
                let is_jpeg = |name: &String| crate::files::is_jpeg(Path::new(name));
                match purge {
                    Purge::Jpegs => files.retain(is_jpeg),
                    Purge::Raws => files.retain(|f| !is_jpeg(f)),
                    _ => {}
                }
                let ending = |f: &String| f[names::stem(f).len()..].to_owned();
                let more: Vec<String> = files.iter().skip(1).map(ending).collect();
                let more = if more.is_empty() { String::new() } else { format!("and {}", more.join(" ")) };
                let name = files.first().cloned().unwrap_or_else(|| photo.name.clone());
                let folder = photo.folder().display().to_string();
                (!self.file_page.off.contains(&id), name, more, folder, bytes_of(photo, purge.part()))
            };
            theme::paint_tick(ui.painter(), at(21.0), Some(is_on));
            theme::focus_ring(ui, &response, Rect::from_center_size(at(21.0), Vec2::splat(18.0)), 4);
            let fade = |c: egui::Color32| if is_on { c } else { c.gamma_multiply(0.5) };
            let left = 106.0;
            let room = rect.width() - left - 12.0;
            let columns = [left, left + room * 0.27, left + room * 0.76, left + room * 0.86];
            let cell = |x: f32, y: f32, text: &str, font, color, width: f32| {
                let text = theme::fit_text(ui.painter(), text, font, fade(color), width);
                ui.painter().galley(at(x) + vec2(0.0, y - text.size().y / 2.0), text, color);
            };
            let width = columns[1] - columns[0] - 10.0;
            let up = if more.is_empty() { 0.0 } else { -7.0 };
            cell(columns[0], up, &name, regular(13.0), p.text, width);
            if !more.is_empty() {
                cell(columns[0], 9.0, &more, regular(11.5), p.muted, width);
            }
            cell(columns[1], 0.0, &folder, regular(13.0), p.muted, columns[2] - columns[1] - 70.0);
            let size = facts::size(size);
            ui.painter().text(at(columns[2]), Align2::RIGHT_CENTER, size, regular(13.0), fade(p.muted));
            if !is_strays && columns[3] + 74.0 < rect.width() {
                paint_marks(ui, &self.cull.photos[all[row]], at(columns[3]));
            }
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, is_on, &name));
            response.on_hover_text_at_pointer(folder);
        });
        if let Some(row) = flip {
            let page = &mut self.file_page;
            if is_strays {
                let path = page.strays[row].path.clone();
                if !page.strays_off.remove(&path) {
                    page.strays_off.insert(path);
                }
            } else if !page.off.remove(&all[row]) {
                page.off.insert(all[row]);
            }
            page.off_version += 1;
        }
    }
}

fn plan_of(more: &mut More, op: Op) -> &mut Plan {
    match op {
        Op::Move => &mut more.moving,
        Op::Export => &mut more.out.export,
        Op::Convert => &mut more.out.converting,
        _ => &mut more.copy,
    }
}

/// Shows the system's window to pick a folder, near this one.
pub fn pick_folder(ctx: &egui::Context, title: &str, now: &Path) -> Receiver<Option<PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if let Some(near) = now.ancestors().find(|a| a.has_root() && a.is_dir()) {
        dialog = dialog.set_directory(near);
    }
    let picked = dialog.pick_folder();
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        _ = tx.send(pollster::block_on(picked).map(|f| f.path().to_owned()));
        ctx.request_repaint();
    });
    rx
}

/// How much is gone when this part of a photo is.
fn bytes_of(photo: &Photo, part: Part) -> u64 {
    match part {
        Part::Jpeg => photo.bytes.saturating_sub(photo.main_bytes),
        Part::Raw => photo.main_bytes,
        _ => photo.bytes,
    }
}

/// A name that no other preset has.
fn free_name(presets: &[PagePreset], name: &str, but: Option<usize>) -> String {
    let is_taken = |name: &str| {
        presets.iter().enumerate().any(|(i, p)| Some(i) != but && p.name.to_lowercase() == name.to_lowercase())
    };
    if !is_taken(name) {
        return name.to_owned();
    }
    (2..).map(|n| format!("{name} {n}")).find(|name| !is_taken(name)).unwrap_or_default()
}

/// The path of a photo at the first place.
fn sample_path(
    ui: &Ui,
    pieces: &[Piece],
    letters: Letters,
    plan: &Plan,
    (id, photo, n): (usize, &Photo, usize),
    about: &About,
    size: f32,
) -> egui::text::LayoutJob {
    let divider = std::path::MAIN_SEPARATOR;
    let target = names::target(pieces, letters, id, photo, n, about.once);
    let beside = [photo.folder().display().to_string()];
    let to = if plan.beside { &beside[..] } else { &plan.to[..] };
    let to = to.first().map(|t| t.trim().trim_end_matches(['\\', '/'])).unwrap_or_default();
    let before = if to.is_empty() { "?".to_owned() } else { to.to_owned() } + &divider.to_string();
    let folders: String = target.folders.iter().map(|f| format!("{f}{divider}")).collect();
    name_editor::path_words(ui, &before, &folders, &target.stem, &about.ending(), size)
}

/// The title of a window with a cross. Returns whether that was clicked.
fn window_title(ui: &mut Ui, text: &str) -> bool {
    let mut close = false;
    theme::area_here(ui, 34.0, theme::row_layout_right(), |ui| {
        close = theme::icon_button(ui, Icon::Cross, "Close (Esc)").clicked();
        ui.with_layout(theme::row_layout(), |ui| ui.label(RichText::new(text).font(heavy(21.0))));
    });
    ui.add_space(6.0);
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_marks_without_any_owner_are_left_over() {
        let dir = std::env::temp_dir().join(format!("nipp-strays-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["A.ARW", "A.xmp", "b.xmp", "C.JPG.xmp", "C.JPG", "d.MP4", "D.xmp", "sub/A.xmp", "sub/x.txt"] {
            fs::write(dir.join(name), b"1").unwrap();
        }
        let found = find_strays(&[dir.clone(), dir.join("sub")]);
        let names: Vec<_> = found.iter().map(|s| s.path.strip_prefix(&dir).unwrap().display().to_string()).collect();
        assert_eq!(names, ["b.xmp", "sub/A.xmp"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn presets_never_share_a_name() {
        let preset = |name: &str| PagePreset { name: name.into(), ..PagePreset::default() };
        let all = [preset("Card"), preset("card 2")];
        assert_eq!(free_name(&all, "Card", None), "Card 3");
        assert_eq!(free_name(&all, "Card", Some(0)), "Card");
        assert_eq!(free_name(&all, "Other", None), "Other");
    }
}
