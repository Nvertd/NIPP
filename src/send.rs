//! "Send to": the selected photos go to a tool, which works on exactly these.

use egui::{Rect, RectAlign, RichText, Sense, Ui, Vec2, vec2};

use crate::app::{App, Pop};
use crate::facts::count;
use crate::icons::Icon;
use crate::keys::Action;
use crate::tasks::Op;
use crate::theme::{self, Btn, Look, bold, palette, regular};

const LATER: &str = "Comes in a later version.";

/// Icon, name, what it does, and where it goes if it is there already.
type Tool = (Icon, &'static str, &'static str, Option<Op>);

const TOOLS: [Tool; 2] = [
    (Icon::Swap, "UV/IR Convert", "Swap color channels. RAW photos only.", None),
    (Icon::Export, "Export", "To another file format, for editing, sharing or the web.", None),
];
const OPERATIONS: [Tool; 4] = [
    (Icon::Pencil, "Rename", "New names from tokens, or search and replace.", Some(Op::Rename)),
    (Icon::Copy, "Copy", "To the PC or another drive, or to several places.", Some(Op::Copy)),
    (Icon::Move, "Move", "To another folder. The originals go once each copy is checked.", Some(Op::Move)),
    (Icon::Bin, "Delete", "More ways to choose, and the Recycle Bin.", Some(Op::Delete)),
];

impl App {
    /// From right to left: Delete, and Send to with its menu.
    pub fn send_buttons(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 8.0;
        let chosen = self.cull.targets().len();
        let tip = if chosen == 0 { "Select photos to delete first" } else { "Delete rejected, unmarked or non-keep" };
        let delete = Btn::new("Delete").icon(Icon::Bin).icon_size(16.0).height(34.0).tip(tip);
        if ui.add_enabled_ui(chosen > 0, |ui| delete.show(ui).clicked()).inner {
            self.pop = None;
            self.open_operations();
        }

        let text = if chosen == 0 { "Send to".to_owned() } else { format!("Send {} to", count(chosen, "photo")) };
        let tip = self.settings.keys.tip("Send to a tool", Action::SendTo);
        let look = if chosen > 0 { Look::Primary } else { Look::Plain };
        let button = Btn::new(&text).end_icon(Icon::Down).height(34.0).look(look).tip(&tip);
        let button = button.show(ui);
        let width = if chosen == 0 { 270.0 } else { 312.0 };
        self.popup(Pop::SendTo, &button, RectAlign::BOTTOM_START, width, |app, ui| app.send_menu(ui, chosen));
    }

    fn send_menu(&mut self, ui: &mut Ui, chosen: usize) {
        if chosen == 0 {
            ui.spacing_mut().item_spacing.y = 4.0;
            theme::title(ui, "Select photos to send first");
            let shown = self.cull.order.len();
            let key = self.settings.keys.label(Action::SelectAll);
            let that = if self.cull.filters.is_on() { " that the filters show" } else { "" };
            let text = match (shown, key.is_empty()) {
                (0, _) => "The filters show no photos.".to_owned(),
                (_, true) => "Click a photo, or drag a box around several.".to_owned(),
                _ => format!("Click a photo, or drag a box around several. {key} selects all {shown}{that}."),
            };
            theme::caption(ui, text);
            return;
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut go = None;
        for tool in &TOOLS {
            go = line(ui, tool).or(go);
        }
        ui.add_space(4.0);
        theme::separator(ui);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.add_space(8.0);
            ui.label(RichText::new("File Operations").font(regular(12.5)).weak());
        });
        for tool in &OPERATIONS {
            go = line(ui, tool).or(go);
        }
        if let Some(op) = go {
            self.send_to(op, self.cull.targets());
        }
    }
}

/// A tool in the menu. Returns where to go when it is clicked.
fn line(ui: &mut Ui, (icon, name, about, tab): &Tool) -> Option<Op> {
    let p = palette(ui.ctx());
    let fade = |c: egui::Color32| c.gamma_multiply(if tab.is_some() { 1.0 } else { 0.5 });
    let about = if tab.is_some() { about } else { LATER };
    let width = ui.available_width();
    let about = ui.painter().layout(about.to_owned(), regular(12.5), fade(p.muted), width - 60.0);
    let sense = if tab.is_some() { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 33.0 + about.size().y), sense);
    if tab.is_some() && response.hovered() {
        ui.painter().rect_filled(rect, 9, p.raised);
    }
    let at = Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), Vec2::splat(20.0));
    icon.paint(ui.painter(), at, fade(p.pick));
    let title = theme::layout_text(ui, *name, bold(14.0));
    let height = title.size().y;
    let top = rect.center().y - (height + 1.0 + about.size().y) / 2.0;
    ui.painter().galley(egui::pos2(rect.left() + 42.0, top), title, fade(p.text));
    ui.painter().galley(egui::pos2(rect.left() + 42.0, top + height + 1.0), about, p.muted);
    theme::focus_ring(ui, &response, rect, 9);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MenuItem, tab.is_some(), *name));
    tab.filter(|_| response.clicked())
}
