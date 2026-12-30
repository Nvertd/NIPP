//! Dialogs in the middle of the window.

use egui::{Align, Align2, Color32, Id, Layout, Modal, Rect, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Quit};
use crate::changelog::{ENTRIES, Entry};
use crate::facts::count;
use crate::keys::{Action, Keys};
use crate::log;
use crate::marks::Tag;
use crate::theme::{self, Btn, Look, bold, caption, palette, regular};

#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    Settings,
    Shortcuts,
    ChangeLog,
    Operations,
    /// Some marks could not be saved, and the app is about to leave them.
    NotSaved,
    /// Path and name of Copy or Move.
    Name,
    /// The presets of Copy or Move.
    Presets,
    /// Names that are taken.
    Clash,
    /// NIPP is about to close while it works.
    Quit,
    /// How UV/IR Convert writes its files.
    Export,
}

/// What windows are shown on, over the page.
const BACKDROP: Color32 = Color32::from_rgba_unmultiplied_const(0x1b, 0x20, 0x36, 0x99);

impl App {
    pub fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.clone() else { return };
        self.leave_key_search(ctx);
        self.take_new_key(ctx);
        let width = match dialog {
            Dialog::Shortcuts => 760.0,
            Dialog::Settings => 800.0,
            Dialog::Name => 820.0,
            Dialog::Presets | Dialog::Clash => 640.0,
            _ => 460.0_f32,
        }
        .min(ctx.content_rect().width() - 40.0);
        // a large window, in which a slip of the mouse should cost nothing
        let is_large = matches!(dialog, Dialog::Operations | Dialog::Export);
        let keeps_open = is_large || matches!(dialog, Dialog::Name | Dialog::Presets | Dialog::Clash);
        let frame = if is_large { theme::popup_frame(ctx, 20).corner_radius(18) } else { theme::dialog_frame(ctx) };
        let shown = Modal::new(Id::unique("dialog")).backdrop_color(BACKDROP).frame(frame).show(ctx, |ui| {
            if !is_large {
                ui.set_width(width - 56.0);
            }
            match &dialog {
                Dialog::Settings => self.settings_dialog(ui),
                Dialog::Shortcuts => shortcuts(ui, &self.settings.keys, self.settings.more.double_click),
                Dialog::ChangeLog => change_log(ui),
                Dialog::Operations => return self.operations_dialog(ui),
                Dialog::NotSaved => return self.not_saved_dialog(ui),
                Dialog::Name => return self.name_dialog(ui),
                Dialog::Presets => return self.presets_dialog(ui),
                Dialog::Clash => return self.clash_dialog(ui),
                Dialog::Quit => return self.quit_dialog(ui),
                Dialog::Export => return self.export_dialog(ui),
            }
            ui.add_space(12.0);
            Btn::new("Close").look(Look::Primary).height(44.0).width(ui.available_width()).show(ui).clicked()
        });
        let is_outside = keeps_open && shown.backdrop_response.clicked();
        if shown.inner || (!is_outside && shown.should_close()) {
            if dialog == Dialog::NotSaved && !shown.inner {
                self.stay();
            }
            self.close_preferences();
            self.close_file_dialogs();
            // it may have opened another one
            if self.dialog.as_ref() == Some(&dialog) {
                self.dialog = None;
                if dialog == Dialog::Export {
                    self.file_page.window = None;
                } else if self.file_page.window.is_some() && matches!(dialog, Dialog::Name | Dialog::Presets) {
                    // back to the window it was opened from
                    self.dialog = Some(Dialog::Export);
                }
            }
        }
    }

    /// Asks what to do with the jobs before closing.
    fn quit_dialog(&mut self, ui: &mut Ui) -> bool {
        heading(ui, "NIPP is still working");
        let all = self.jobs.tasks.all();
        if let Some(job) = all.first() {
            let done = job.live().record.done();
            let mut text = format!("{}, {done} of {} done.", job.op.doing(), count(job.items.len(), job.unit()));
            if all.len() > 1 {
                text += &format!(" {} in the queue.", count(all.len() - 1, "more job"));
            }
            ui.label(text);
        }
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        let choices = [
            ("Finish, then close", "Everything in the queue is done first.", Look::Primary),
            ("Stop safely and close", "The photo in work is finished. The rest waits in the history.", Look::Plain),
            ("Keep working", "", Look::Plain),
        ];
        let mut close = all.is_empty();
        for (i, (title, about, look)) in choices.into_iter().enumerate() {
            let height = if about.is_empty() { 40.0 } else { 54.0 };
            let button = Btn::new("").look(look).height(height).width(ui.available_width()).show(ui);
            let p = palette(ui.ctx());
            let color = if look == Look::Primary { p.on_primary } else { p.text };
            let middle = button.rect.center();
            let up = if about.is_empty() { 0.0 } else { 9.0 };
            ui.painter().text(middle - vec2(0.0, up), Align2::CENTER_CENTER, title, bold(14.5), color);
            ui.painter().text(middle + vec2(0.0, 10.0), Align2::CENTER_CENTER, about, regular(12.5), color);
            if button.clicked() {
                close = true;
                self.quit = [Quit::WhenDone, Quit::Stopping, Quit::No][i];
                if self.quit == Quit::Stopping {
                    for job in self.jobs.tasks.stop_all() {
                        self.jobs.history.add(job.live().record.clone());
                    }
                }
            }
        }
        close
    }

    fn not_saved_dialog(&mut self, ui: &mut Ui) -> bool {
        heading(ui, "Some marks are not saved");
        let mut problems: Vec<String> = self.cull.photos.iter().filter_map(|p| p.not_saved.clone()).collect();
        ui.label(format!("The marks of {} could not be saved.", count(problems.len(), "photo")));
        problems.dedup();
        problem_list(ui, &problems);
        ui.add_space(12.0);
        let mut close = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 8.0) / 2.0;
            if Btn::new("Leave without them").height(44.0).width(width).show(ui).clicked() {
                self.finish_leaving(ui.ctx());
                close = true;
            }
            if Btn::new("Try again").look(Look::Primary).height(44.0).width(width).show(ui).clicked() {
                self.save_again();
                close = true;
            }
        });
        close
    }
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::heavy(24.0)));
    ui.add_space(4.0);
}

fn problem_list(ui: &mut Ui, problems: &[String]) {
    ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
        for problem in problems.iter().take(200) {
            ui.label(RichText::new(problem).small().color(palette(ui.ctx()).error));
        }
    });
}

/// All shortcuts with the keys they have now, and what the mouse does.
fn shortcut_list(keys: &Keys, double_click: bool) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    let mut add = |actions: &[Action], what: &str| {
        let labels: Vec<String> = actions.iter().flat_map(|a| keys.of(*a)).map(|c| c.label()).collect();
        if !labels.is_empty() {
            list.push((labels.join("  "), what.to_owned()));
        }
    };
    add(&[Action::Previous, Action::Next], "Previous or next photo in the group");
    add(&[Action::Up, Action::Down], "Previous or next group. In the grid, one row.");
    add(&[Action::PageUp, Action::PageDown], "One page in the grid");
    add(&[Action::First, Action::Last], "First or last photo");
    for action in [Action::Keep, Action::Reject, Action::Reset] {
        add(&[action], &action.name());
    }
    // together on a line only as long as the keys follow each other
    let stars = [0, 1, 2, 3, 4, 5].map(Action::Stars);
    if stars.iter().any(|a| keys.is_changed(*a)) {
        for action in stars {
            add(&[action], &action.name());
        }
    } else {
        add(&stars, "Stars, from none to 5");
    }
    let tags: Vec<Tag> = Tag::ALL.into_iter().filter(|tag| !keys.of(Action::Color(*tag)).is_empty()).collect();
    if tags.iter().any(|tag| keys.is_changed(Action::Color(*tag))) {
        for tag in tags {
            add(&[Action::Color(tag)], &Action::Color(tag).name());
        }
    } else {
        let names: Vec<&str> = tags.iter().map(|tag| tag.name()).collect();
        let actions: Vec<Action> = tags.iter().map(|tag| Action::Color(*tag)).collect();
        add(&actions, &format!("Color tags: {}", names.join(", ").to_lowercase()));
    }
    use Action::*;
    for action in [
        Magnify,
        PhotoOrGrid,
        Grid,
        Grouping,
        Filters,
        MarkingBar,
        Advance,
        SelectAll,
        SendTo,
        Data,
        Home,
        Browse,
        Shortcuts,
    ] {
        add(&[action], &action.name());
    }
    let fixed = [
        ("Esc", "One step back"),
        ("Tab", "Go to the next button or field"),
        ("Hold mouse", "Magnify while held. Move away to glide, further is faster."),
        ("Scroll", "Magnify the photo"),
        (if cfg!(target_os = "macos") { "Cmd or Shift+click" } else { "Ctrl or Shift+click" }, "Select several"),
        ("Left drag", "In the grid, select photos fully inside the box"),
        ("Right drag", "In the grid, select every photo the box touches"),
        (if cfg!(target_os = "macos") { "Cmd+drag" } else { "Ctrl+drag" }, "Add to the selection"),
        ("Click the gray area", "In the grid, deselect"),
        ("Drag a line", "Resize the sections. Double-click to reset."),
    ];
    if double_click {
        list.push(("Double-click".to_owned(), "In the grid, open the photo".to_owned()));
    }
    list.extend(fixed.map(|(key, what)| (key.to_owned(), what.to_owned())));
    list
}

/// A key as it looks on the keyboard.
pub fn key_cap(ui: &mut Ui, key: &str) {
    let p = palette(ui.ctx());
    let key = theme::layout_text(ui, key, bold(11.5));
    let (cap, _) = ui.allocate_exact_size(vec2((key.size().x + 14.0).max(23.0), key.size().y + 8.0), Sense::hover());
    ui.painter().rect_filled(cap, 5, p.text.gamma_multiply(0.16));
    ui.painter().galley(cap.center() - key.size() / 2.0, key, p.text);
}

fn shortcuts(ui: &mut Ui, keys: &Keys, double_click: bool) {
    heading(ui, "Shortcuts");
    caption(ui, "Keys can be changed in the settings.");
    let p = palette(ui.ctx());
    let list = shortcut_list(keys, double_click);
    let wide = ui.available_width() > 560.0;
    let columns = if wide { 2 } else { 1 };
    let height = ui.ctx().content_rect().height() - 250.0;
    ScrollArea::vertical().max_height(height).show(ui, |ui| {
        let rows = list.len().div_ceil(columns);
        let width = (ui.available_width() - 20.0 * (columns - 1) as f32) / columns as f32;
        for row in 0..rows {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                for column in 0..columns {
                    let Some((key, what)) = list.get(column * rows + row) else { continue };
                    let key = theme::fit_text(ui.painter(), key, bold(11.5), p.text, 130.0);
                    let text = ui.painter().layout(what.clone(), regular(13.5), p.text, width - 154.0);
                    let height = text.size().y.max(24.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                    let cap = Rect::from_min_size(rect.min, key.size() + vec2(14.0, 8.0));
                    ui.painter().rect_filled(cap, 5, p.text.gamma_multiply(0.16));
                    ui.painter().galley(cap.center() - key.size() / 2.0, key, p.text);
                    let top = if text.size().y > 24.0 { 0.0 } else { (24.0 - text.size().y) / 2.0 };
                    ui.painter().galley(rect.min + vec2(154.0, top), text, p.text);
                }
            });
        }
    });
}

fn change_log(ui: &mut Ui) {
    heading(ui, "Change log");
    let height = (ui.ctx().content_rect().height() * 0.54).min(400.0);
    ScrollArea::vertical().max_height(height).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, entry) in ENTRIES.iter().enumerate() {
            let new_date = i == 0 || ENTRIES[i - 1].date != entry.date;
            change(ui, entry, new_date, i == 0, i + 1 == ENTRIES.len());
        }
    });
}

/// One version on the time line: when at the left, what at the right.
fn change(ui: &mut Ui, entry: &Entry, new_date: bool, is_first: bool, is_last: bool) {
    const LEFT: f32 = 108.0;
    const RIGHT: f32 = LEFT + 32.0;
    let p = palette(ui.ctx());
    let text = ui.painter().layout(entry.text.to_owned(), regular(15.0), p.text, ui.available_width() - RIGHT - 8.0);
    let height = 13.0 + text.size().y + 5.0 + 20.0 + 13.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let paint = ui.painter();
    let line_x = rect.left() + LEFT + 16.0;
    let dot = pos2(line_x, rect.top() + 23.5);
    let top = if is_first { dot.y } else { rect.top() };
    let bottom = if is_last { dot.y } else { rect.bottom() };
    paint.vline(line_x, top..=bottom, Stroke::new(2.0, p.text));
    paint.circle_filled(dot, 6.5, p.text);

    let mut y = rect.top() + 13.0;
    let mut right_line = |text: String, font: egui::FontId, color: Color32| {
        let text = paint.layout_no_wrap(text, font, color);
        let size = text.size();
        paint.galley(pos2(rect.left() + LEFT - size.x, y), text, color);
        y += size.y;
    };
    if new_date {
        right_line(entry.date.to_owned(), bold(16.0), p.text);
    }
    right_line(format!("v{}", entry.version), regular(13.0), p.muted);

    let mut x = rect.left() + RIGHT;
    let pills_y = rect.top() + 13.0 + text.size().y + 5.0;
    paint.galley(pos2(x, rect.top() + 13.0), text, p.text);
    let stage = if entry.stage.is_empty() { "Release" } else { entry.stage };
    let dark = Color32::from_rgb(0x20, 0x22, 0x25);
    let (fill, color) = match stage.split(' ').next() {
        Some("Alpha") => (Color32::from_rgb(0xff, 0x9a, 0x5c), dark),
        Some("Beta") => (Color32::from_rgb(0x5b, 0xb8, 0xf5), dark),
        Some("RC") => (Color32::from_rgb(0xfb, 0xc0, 0x2d), dark),
        _ => (Color32::from_rgb(0x2d, 0x9d, 0x5f), Color32::WHITE),
    };
    for (name, fill, color) in [(stage, Some(fill), color), (entry.kind, None, p.muted)] {
        let name = paint.layout_no_wrap(name.to_owned(), bold(11.5), color);
        let pill = Rect::from_min_size(pos2(x, pills_y), name.size() + vec2(14.0, 3.0));
        match fill {
            Some(fill) => _ = paint.rect_filled(pill, 6, fill),
            None => _ = paint.rect_stroke(pill, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside),
        }
        paint.galley(pill.center() - name.size() / 2.0, name, color);
        x = pill.right() + 6.0;
    }
}

/// Opens a file in the program Windows has set for it.
pub fn open_file(path: &std::path::Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(path).spawn() {
        log::write(&format!("ERROR opening {}: {e}", path.display()));
    }
}

pub fn centered(ui: &mut Ui, area: Rect, content: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_center_size(area.center(), vec2(area.width(), 90.0));
    theme::area(ui, rect, Layout::top_down(Align::Center), content);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Combo;
    use egui::Key;

    /// Everything the list says it does.
    fn lines(keys: &Keys) -> Vec<String> {
        shortcut_list(keys, true).into_iter().map(|(keys, what)| format!("{keys} = {what}")).collect()
    }

    #[test]
    fn changed_keys_stay_in_the_list() {
        let mut keys = Keys::default();
        assert!(lines(&keys).iter().any(|l| l == "0  1  2  3  4  5 = Stars, from none to 5"));
        let usual = lines(&keys).len();
        keys.set(Action::Stars(3), &[Combo::tapped(Key::Y)]);
        let list = lines(&keys);
        assert_eq!(list.len(), usual + 5, "{list:#?}");
        assert!(list.iter().any(|l| l.starts_with("Y = ")) && list.iter().any(|l| l.starts_with("2 = ")));

        let green = Tag::ALL.into_iter().find(|t| !keys.of(Action::Color(*t)).is_empty()).unwrap();
        keys.set(Action::Color(green), &[Combo::tapped(Key::T)]);
        let all: Vec<String> = Action::all().filter_map(|a| keys.of(a).first().map(|c| c.label())).collect();
        let shown = shortcut_list(&keys, true).into_iter().map(|(keys, _)| keys).collect::<Vec<_>>().join("  ");
        for key in all {
            assert!(shown.split("  ").any(|k| k == key), "{key} is missing");
        }
        assert!(!shortcut_list(&keys, false).iter().any(|(k, _)| k == "Double-click"));
    }
}
