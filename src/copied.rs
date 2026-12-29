//! How many photos are copied, on the home page, and the popup that says where
//! the copies are.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui::{Id, Rect, Response, RichText, Sense, Ui, Vec2, vec2};

use crate::app::App;
use crate::copies::{Tally, There};
use crate::dialogs::open_file;
use crate::facts::{self, count};
use crate::file_page::pick_folder;
use crate::icons::Icon;
use crate::photo::Photo;
use crate::places::{Drive, Kind};
use crate::system;
use crate::tasks::Op;
use crate::theme::{self, Btn, bold, caption, palette, regular};

/// The folder of a drive, or none for everything that is open.
type Which = Option<PathBuf>;

const WIDTH: f32 = 430.0;
/// How long the mouse has to rest, and how long it may be away, in seconds.
const OPENS: f64 = 0.18;
const CLOSES: f64 = 0.3;

#[derive(Default)]
pub struct AboutCopies {
    /// What the mouse is on, since when, and where that is.
    on: Option<(Which, f64, Rect)>,
    /// What the popup is about, and when the mouse was last there.
    open: Option<(Which, f64, Rect)>,
    /// Counting takes a moment with thousands of photos.
    tallies: HashMap<Which, ([u64; 3], Rc<Tally>)>,
    picker: Option<(Which, Receiver<Option<PathBuf>>)>,
}

impl AboutCopies {
    /// Tells of something that opens the popup.
    pub fn touch(&mut self, which: Which, response: &Response) {
        let now = response.ctx.input(|i| i.time);
        if response.clicked() {
            self.open = Some((which, now, response.rect));
        } else if response.hovered() {
            let since = match &self.on {
                Some((on, since, _)) if *on == which => *since,
                _ => now,
            };
            self.on = Some((which, since, response.rect));
        } else if self.on.as_ref().is_some_and(|(on, ..)| *on == which) {
            self.on = None;
        }
    }

    pub fn close(&mut self) {
        (self.on, self.open) = (None, None);
    }
}

/// "10 of 46 copied", and whether that is all.
pub fn copied_words(tally: &Tally) -> (String, bool) {
    match tally.copied == tally.all {
        true if tally.checked == tally.all => ("All copied and checked".to_owned(), true),
        true => ("All copied".to_owned(), true),
        false => (format!("{} of {} copied", tally.copied, tally.all), false),
    }
}

impl App {
    pub fn tally_of(&mut self, drive: Option<&Drive>) -> Rc<Tally> {
        let which = drive.map(|d| d.folder.clone());
        let files = drive.and_then(|d| d.photos.clone()).unwrap_or_default();
        let listed = if drive.is_some() { std::sync::Arc::as_ptr(&files) as u64 } else { 0 };
        let key = [self.copies.version, self.cull.version, listed];
        if let Some((old, tally)) = self.home.about.tallies.get(&which)
            && *old == key
        {
            return tally.clone();
        }
        let tally = Rc::new(match &which {
            // what is open is known better
            Some(folder) if !self.is_open(folder) => self.copies.tally_files(&files),
            _ => self.copies.tally(self.photos_of(&which).into_iter()),
        });
        self.home.about.tallies.insert(which, (key, tally.clone()));
        tally
    }

    fn is_open(&self, folder: &Path) -> bool {
        self.scan.is_none() && !self.cull.is_empty() && self.places.iter().any(|p| p.path == folder)
    }

    fn photos_of(&self, which: &Which) -> Vec<&Photo> {
        let is_in = |p: &&Photo| which.as_ref().is_none_or(|folder| p.place.path == *folder);
        self.cull.live().map(|i| &self.cull.photos[i]).filter(is_in).collect()
    }

    /// How much of what is open is copied, for cards and sticks.
    pub fn copied_line(&mut self, ui: &mut Ui) {
        if self.places.iter().any(|p| p.kind == Kind::Folder) {
            return;
        }
        let p = palette(ui.ctx());
        let tally = self.tally_of(None);
        let left = tally.all - tally.copied;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let mut right = rect.right();
        if left > 0 {
            let text = match (tally.copied, tally.all) {
                (0, 1) => "Copy it".to_owned(),
                (0, all) => format!("Copy all {all}"),
                _ if left == 1 => "Copy the other one".to_owned(),
                _ => format!("Copy the other {left}"),
            };
            let button = theme::area(ui, rect, theme::row_layout_right(), |ui| Btn::new(&text).small().show(ui));
            right = button.rect.left() - 10.0;
            if button.clicked() {
                let is_left = |i: &usize| self.copies.copy_of(&self.cull.photos[*i]).is_none();
                let rest = self.cull.live().filter(is_left).collect();
                self.home.about.close();
                self.send_to(Op::Copy, rest);
            }
        }
        let area = rect.with_max_x(right);
        let response = ui.interact(area, ui.scope_id().with("copied"), Sense::click());
        let (text, is_all) = copied_words(&tally);
        let color = match () {
            _ if self.copies.is_looking() => p.muted,
            _ if is_all && tally.checked == tally.all => p.keep,
            _ => p.text,
        };
        let text = theme::layout_text(ui, text, bold(13.0));
        let icon = Rect::from_center_size(area.left_center() + vec2(8.0, 0.0), Vec2::splat(16.0));
        Icon::Copy.paint(ui.painter(), icon, p.muted);
        let at = area.right_center() - vec2(text.size().x, text.size().y / 2.0);
        let bar = Rect::from_min_max(area.left_center() + vec2(26.0, -3.5), egui::pos2(at.x - 10.0, area.center().y + 3.5));
        bar_of(ui, bar, share(tally.copied, tally.all), true);
        ui.painter().galley_with_override_text_color(at, text, color);
        theme::focus_ring(ui, &response, area.expand2(vec2(3.0, 0.0)), 7);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Where the copies are"));
        self.home.about.touch(None, &response);
    }

    /// Opens after the mouse rested on the words, and stays while it is in it.
    pub fn copies_popup(&mut self, ctx: &egui::Context) {
        self.take_copies_folder();
        let now = ctx.input(|i| i.time);
        let about = &mut self.home.about;
        if let Some((which, since, rect)) = about.on.clone() {
            let is_open = about.open.as_ref().is_some_and(|(open, ..)| *open == which);
            if is_open || now - since >= OPENS {
                about.open = Some((which, now, rect));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(OPENS - (now - since)));
            }
        }
        let Some((which, last, rect)) = about.open.clone() else { return };
        let id = Id::unique("copies popup");
        let height = ctx.memory(|m| m.area_rect(id)).map_or(220.0, |r| r.height());
        let screen = ctx.content_rect();
        let is_above = rect.bottom() + 6.0 + height > screen.bottom() - 6.0 && rect.top() - 6.0 - height > screen.top();
        let y = if is_above { rect.top() - 6.0 - height } else { rect.bottom() + 6.0 };
        let shown = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(rect.left(), y))
            .constrain_to(screen.shrink(6.0))
            .show(ctx, |ui| {
                theme::popup_frame(ctx, 13).show(ui, |ui| {
                    ui.set_width(WIDTH - 26.0);
                    self.copies_list(ui, &which);
                });
            });
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        // the way from the words to the popup counts too
        let near = shown.response.rect.expand(6.0);
        let is_in = pointer.is_some_and(|at| near.contains(at) || rect.expand(3.0).contains(at));
        let about = &mut self.home.about;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || self.dialog.is_some() {
            about.close();
        } else if is_in {
            if let Some(open) = &mut about.open {
                open.1 = now;
            }
        } else if now - last > CLOSES {
            about.open = None;
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64(CLOSES - (now - last) + 0.02));
        }
    }

    fn copies_list(&mut self, ui: &mut Ui, which: &Which) {
        let p = palette(ui.ctx());
        let drive = which.as_ref().and_then(|f| self.watcher.drives().into_iter().find(|d| d.folder == *f));
        if which.is_some() && drive.is_none() {
            self.home.about.close();
            return;
        }
        let tally = self.tally_of(drive.as_ref());
        ui.spacing_mut().item_spacing.y = 7.0;
        let most = (ui.ctx().content_rect().height() - 160.0).max(120.0);
        egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
            for spot in &tally.spots {
                let lost = match spot.there {
                    There::NotFound => "Not found",
                    There::NotConnected => "Not connected",
                    _ => "",
                };
                let fade = |c: egui::Color32| if lost.is_empty() { c } else { c.gamma_multiply(0.6) };
                let path = spot.path.display().to_string();
                theme::area_here(ui, 28.0, theme::row_layout_right(), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if lost.is_empty() && Btn::new("Open").small().tip("Open this folder").show(ui).clicked() {
                        open_file(&spot.path);
                    }
                    let when = if lost.is_empty() { when(spot.when) } else { lost.to_owned() };
                    ui.label(RichText::new(when).font(regular(12.5)).color(fade(p.muted)));
                    ui.with_layout(theme::row_layout(), |ui| {
                        let width = ui.available_width() - 4.0;
                        let text = theme::fit_text(ui.painter(), &path, bold(13.0), fade(p.text), width);
                        ui.label(text).on_hover_text(&path);
                    });
                });
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                let text = match lost {
                    "" => format!("{} of {}", spot.photos, tally.all),
                    _ => format!("had {} of {}", spot.photos, tally.all),
                };
                let text = ui.painter().layout_no_wrap(text, bold(12.5), fade(p.text));
                let width = text.size().x.max(62.0);
                let at = row.right_center() - vec2(text.size().x, text.size().y / 2.0);
                ui.painter().galley(at, text, p.text);
                let bar = Rect::from_min_max(row.left_center() - vec2(0.0, 3.5), row.right_center() + vec2(-width - 10.0, 3.5));
                bar_of(ui, bar, share(spot.photos, tally.all), lost.is_empty());
                theme::separator(ui);
            }
            if tally.spots.is_empty() {
                ui.label(RichText::new("NIPP knows no copies of these photos").weak());
                theme::separator(ui);
            }
        });
        let is_known = which.as_ref().is_none_or(|folder| self.is_open(folder));
        theme::area_here(ui, 30.0, theme::row_layout_right(), |ui| {
            if self.copies.is_searching() {
                if Btn::new("Stop").small().show(ui).clicked() {
                    self.copies.stop_search();
                }
            } else {
                let tip = match is_known {
                    true => "Finds copies that other apps made, by name, size and time taken",
                    false => "Open this card first, so that its photos are known",
                };
                let button = ui.add_enabled_ui(is_known, |ui| Btn::new("Look for copies").small().tip(tip).show(ui));
                if button.inner.clicked() && self.home.about.picker.is_none() {
                    let near = tally.spots.first().map(|s| s.path.clone()).unwrap_or_default();
                    let picker = pick_folder(ui.ctx(), "Look for copies in", &near);
                    self.home.about.picker = Some((which.clone(), picker));
                }
            }
            ui.with_layout(theme::row_layout(), |ui| {
                let is_lost = tally.spots.iter().any(|s| matches!(s.there, There::NotFound | There::NotConnected));
                let text = match () {
                    _ if self.copies.is_searching() => "Looking for copies ...",
                    _ if self.copies.is_looking() => "Checking the folders ...",
                    _ if is_lost => "What can't be found isn't counted.",
                    _ => "",
                };
                caption(ui, text);
            });
        });
    }

    fn take_copies_folder(&mut self) {
        let Some((which, picker)) = &self.home.about.picker else { return };
        let picked = match picker.try_recv() {
            Err(TryRecvError::Empty) => return,
            picked => picked.ok().flatten(),
        };
        let which = which.clone();
        self.home.about.picker = None;
        if let Some(dir) = picked {
            let is_in = |p: &&Photo| which.as_ref().is_none_or(|folder| p.place.path == *folder);
            let photos: Vec<&Photo> = self.cull.live().map(|i| &self.cull.photos[i]).filter(is_in).collect();
            self.copies.search(dir, &photos);
            let text = format!("Looking for copies of {}", count(photos.len(), "photo"));
            self.toast(text);
        }
    }
}

fn share(n: usize, all: usize) -> f32 {
    n as f32 / all.max(1) as f32
}

/// A yellow bar for a share of something, or a gray one.
pub fn bar_of(ui: &Ui, rect: Rect, share: f32, is_there: bool) {
    let p = palette(ui.ctx());
    ui.painter().rect_filled(rect, 4, p.line);
    if share > 0.0 {
        let width = (rect.width() * share.min(1.0)).max(7.0);
        let color = if is_there { p.pick } else { p.muted.gamma_multiply(0.6) };
        ui.painter().rect_filled(rect.with_max_x(rect.left() + width), 4, color);
    }
}

/// "Today, 14:05", or the day.
fn when(seconds: i64) -> String {
    let (day, time) = facts::moment(seconds);
    let today = facts::moment(system::now()).0;
    if day == today { format!("Today, {time}") } else { format!("{day}, {time}") }
}
