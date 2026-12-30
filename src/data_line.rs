//! The line about the photo in view, and under it everything known about the
//! photo. What the line shows can be changed: values are dragged onto it,
//! along it and off it.

use egui::{
    Align, CursorIcon, Id, LayerId, Order, Painter, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2, pos2,
    vec2,
};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::cull::Headline;
use crate::facts::{self, date_name};
use crate::icons::{Icon, paint_star};
use crate::keys::Action;
use crate::marks::Flag;
use crate::photo::Photo;
use crate::theme::{self, Btn, Look, bold, palette, regular};

/// Something known about a photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Fact {
    Name,
    Place,
    Folder,
    Kind,
    Size,
    Dimensions,
    Orientation,
    ColorSpace,
    Date,
    Time,
    Shutter,
    Aperture,
    Iso,
    Compensation,
    Program,
    Metering,
    WhiteBalance,
    Flash,
    Camera,
    Firmware,
    Lens,
    Focal,
    Drive,
    Sequence,
    ShutterCount,
    Mark,
    Stars,
    Color,
    Keywords,
}

use Fact::*;

/// All facts, in the parts the panel shows them in.
const PARTS: [(&str, &[Fact]); 4] = [
    ("File", &[Name, Place, Folder, Kind, Size, Dimensions, Orientation, ColorSpace]),
    ("Exposure", &[Date, Time, Shutter, Aperture, Iso, Compensation, Program, Metering, WhiteBalance, Flash]),
    ("Camera", &[Camera, Firmware, Lens, Focal, Drive, Sequence, ShutterCount]),
    ("Tags", &[Mark, Stars, Color, Keywords]),
];

/// What the line shows until it is changed.
pub const USUAL: [Fact; 7] = [Name, Place, Time, Focal, Aperture, Shutter, Iso];

const NOT_RECORDED: &str = "Not recorded";

impl Fact {
    fn name(self) -> &'static str {
        match self {
            Name => "Name",
            Place => "Position",
            Folder => "Folder",
            Kind => "Type",
            Size => "Size",
            Dimensions => "Dimensions",
            Orientation => "Orientation",
            ColorSpace => "Color space",
            Date => "Date",
            Time => "Time",
            Shutter => "Shutter speed",
            Aperture => "Aperture",
            Iso => "ISO",
            Compensation => "Compensation",
            Program => "Program",
            Metering => "Metering",
            WhiteBalance => "White balance",
            Flash => "Flash",
            Camera => "Camera",
            Firmware => "Firmware",
            Lens => "Lens",
            Focal => "Focal length",
            Drive => "Drive",
            Sequence => "Shot in burst",
            ShutterCount => "Shutter count",
            Mark => "Mark",
            Stars => "Rating",
            Color => "Color tag",
            Keywords => "Keywords",
        }
    }

    /// For the panel. `place` is where the photo is in the list, such as
    /// "3 / 11".
    fn value(self, photo: &Photo, place: &str) -> String {
        let m = &*photo.meta;
        let marks = &photo.marks;
        let or = |v: Option<String>| v.unwrap_or_else(|| NOT_RECORDED.to_owned());
        match self {
            Name => photo.title(),
            Place => place.to_owned(),
            Folder => photo.folder().display().to_string(),
            Kind => match (&m.sensor, photo.form, m.bits) {
                (Some(sensor), ..) => format!("Sony RAW, {}-bit", sensor.bits),
                (None, crate::files::Form::Raw, _) => "Sony RAW".to_owned(),
                (None, form, Some(bits)) => format!("{}, {bits}-bit", form.name()),
                (None, form, None) => form.name().to_owned(),
            },
            Size => facts::size(photo.bytes),
            Dimensions => format!("{} × {}", m.width, m.height),
            Orientation => facts::orientation(photo).to_owned(),
            ColorSpace => facts::color_space(m).to_owned(),
            Date => date_name(facts::date(photo)),
            Time => facts::time(photo),
            Shutter => or(facts::shutter(m)),
            // the icon is an f already
            Aperture => or(facts::aperture(m).map(|f| f.trim_start_matches("f/").to_owned())),
            Iso => or(m.iso.map(|i| i.to_string())),
            Compensation => or(m.compensation.map(facts::ev)),
            Program => facts::program(m).to_owned(),
            Metering => facts::metering(m).to_owned(),
            WhiteBalance => facts::white_balance(m).to_owned(),
            Flash => facts::flash(m).to_owned(),
            Camera => facts::or_unknown(format!("{} {}", m.make, m.model).trim()).to_owned(),
            Firmware => facts::or_unknown(&m.firmware).to_owned(),
            Lens => facts::or_unknown(&m.lens).to_owned(),
            Focal => or(facts::focal(m)),
            Drive => m.drive.name().to_owned(),
            Sequence => or(m.sequence.map(|n| n.to_string())),
            ShutterCount => or(m.shutter_count.map(|n| n.to_string())),
            Mark => facts::flag(marks).to_owned(),
            Stars => facts::stars(marks.stars),
            Color => marks.tag.map_or("None", |t| t.name()).to_owned(),
            Keywords if marks.keywords.is_empty() => "None".to_owned(),
            Keywords => marks.keywords.join(", "),
        }
    }

    /// For the line, where it stands without its name. Nothing if there is
    /// nothing to say.
    fn short(self, photo: &Photo, place: &str) -> Option<String> {
        let marks = &photo.marks;
        let is_empty = match self {
            Mark => marks.flag.is_none(),
            Stars => marks.stars == 0,
            Color => marks.tag.is_none(),
            Keywords => marks.keywords.is_empty(),
            Dimensions => photo.meta.width == 0,
            _ => false,
        };
        let value = self.value(photo, place);
        if is_empty || value.is_empty() || value == NOT_RECORDED {
            return None;
        }
        Some(match self {
            Folder => photo.folder().file_name().map_or(value, |name| name.to_string_lossy().into_owned()),
            Iso => format!("ISO {value}"),
            Firmware => format!("Firmware {value}"),
            Sequence => format!("Shot {value}"),
            ShutterCount => format!("Shutter count {value}"),
            Stars => marks.stars.to_string(),
            _ => value,
        })
    }

    /// Only where one is clear without a word.
    fn icon(self, photo: &Photo) -> Option<Icon> {
        Some(match self {
            Place => Icon::Number,
            Folder => Icon::Folder,
            Size => Icon::Card,
            Dimensions => Icon::Dimensions,
            Orientation if photo.meta.is_vertical() => Icon::Vertical,
            Orientation => Icon::Horizontal,
            Date => Icon::Calendar,
            Time => Icon::Clock,
            Shutter => Icon::Timer,
            Aperture => Icon::Aperture,
            Compensation => Icon::Compensation,
            Metering => Icon::Metering,
            WhiteBalance => Icon::Thermometer,
            Flash => Icon::Bolt,
            Camera => Icon::Camera,
            Lens => Icon::Lens,
            Focal => Icon::Focal,
            Drive => Icon::Stack,
            Mark if photo.marks.flag == Some(Flag::Reject) => Icon::Cross,
            Mark => Icon::Check,
            Stars => Icon::Star,
            Keywords => Icon::Tag,
            Name | Kind | ColorSpace | Iso | Program | Firmware | Sequence | ShutterCount | Color => return None,
        })
    }
}

/// Keeps every fact once.
pub fn repair(line: &mut Vec<Fact>) {
    let mut seen = Vec::new();
    line.retain(|fact| {
        !seen.contains(fact) && {
            seen.push(*fact);
            true
        }
    });
}

/// Puts a fact at a place of the line, counted before it is moved.
fn put(line: &mut Vec<Fact>, fact: Fact, place: usize) {
    let mut place = place.min(line.len());
    if let Some(from) = line.iter().position(|f| *f == fact) {
        line.remove(from);
        if from < place {
            place -= 1;
        }
    }
    line.insert(place, fact);
}

#[derive(Default)]
pub struct DataLine {
    pub is_open: bool,
    is_editing: bool,
    dragged: Option<Dragged>,
}

struct Dragged {
    fact: Fact,
    from_line: bool,
}

impl DataLine {
    pub fn toggle(&mut self) {
        *self = DataLine { is_open: !self.is_open, ..DataLine::default() };
    }

    /// One step back with Escape. Returns whether there was one.
    pub fn step_back(&mut self) -> bool {
        self.dragged.take().is_some() || std::mem::take(&mut self.is_editing)
    }

    /// After another folder was opened.
    pub fn reset(&mut self) {
        *self = DataLine { is_open: self.is_open, ..DataLine::default() };
    }
}

const ROW: f32 = 30.0;
const ICON: f32 = 14.0;
/// The widest a single value gets.
const WIDEST: f32 = 280.0;
const FONT: f32 = 13.0;

/// A value on the line, with its icon.
struct Piece {
    fact: Option<Fact>,
    icon: Option<Icon>,
    text: std::sync::Arc<egui::Galley>,
    tint: Option<egui::Color32>,
}

impl Piece {
    fn new(ui: &Ui, fact: Fact, photo: &Photo, place: &str, color: egui::Color32, is_editing: bool) -> Option<Piece> {
        let p = palette(ui.ctx());
        let (text, color) = match fact.short(photo, place) {
            Some(text) => (text, color),
            None if is_editing => (fact.name().to_owned(), p.muted),
            None => return None,
        };
        let tint = match fact {
            Color => photo.marks.tag.map(|tag| tag.color()),
            Mark => photo.marks.flag.map(|flag| if flag == Flag::Keep { p.keep } else { p.reject }),
            Stars if photo.marks.stars > 0 => Some(p.pick),
            _ => None,
        };
        let text = theme::fit_text(ui.painter(), &text, regular(FONT), color, WIDEST);
        Some(Piece { fact: Some(fact), icon: fact.icon(photo), text, tint })
    }

    fn icon_width(&self) -> f32 {
        let has_dot = self.fact == Some(Color) && self.tint.is_some();
        if self.icon.is_some() || has_dot { ICON + 5.0 } else { 0.0 }
    }

    fn width(&self) -> f32 {
        self.icon_width() + self.text.size().x
    }

    fn paint(&self, painter: &Painter, left: Pos2, color: egui::Color32) {
        let at = Rect::from_center_size(left + vec2(ICON / 2.0, 0.0), Vec2::splat(ICON));
        match (self.icon, self.tint) {
            (Some(Icon::Star), Some(tint)) => paint_star(painter, at, tint),
            (Some(icon), tint) => icon.paint_lines(painter, at, tint.unwrap_or(color), 2.0),
            (None, Some(tint)) => _ = painter.rect_filled(at.shrink(1.5), 3, tint),
            (None, None) => {}
        }
        let at = left + vec2(self.icon_width(), -self.text.size().y / 2.0);
        painter.galley(at, self.text.clone(), color);
    }
}

impl App {
    /// The line about the photo. A click shows everything about it.
    pub fn data_line(&mut self, ui: &mut Ui) {
        let enabled = !self.cull.selected.is_empty();
        if !enabled || self.cull.current.is_none() || !self.cull_page.data.is_open {
            self.cull_page.data.is_editing = false;
            self.cull_page.data.dragged = None;
        }
        if self.cull_page.data.is_editing {
            return self.edited_line(ui);
        }
        let p = palette(ui.ctx());
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
        let hovered = enabled && response.hovered();
        ui.painter().rect_filled(rect, 9, if hovered { p.raised } else { p.background });
        let color = if hovered { p.text } else { p.muted };

        let plain = |text: String| {
            let text = ui.painter().layout_no_wrap(text, regular(FONT), color);
            Piece { fact: None, icon: None, text, tint: None }
        };
        let pieces: Vec<Piece> = match self.cull.headline(!self.cull_page.photo_view) {
            Headline::Text(text) => vec![plain(text)],
            Headline::Photo { photo, place, more } => {
                let photo = &self.cull.photos[photo];
                let facts = self.settings.data_line.iter();
                let facts = facts.filter_map(|fact| Piece::new(ui, *fact, photo, &place, color, false));
                facts.chain(more.into_iter().map(plain)).collect()
            }
        };
        let (mut x, right) = (rect.left() + 10.0, rect.right() - 34.0);
        let mut pointed = None;
        let mut is_cut = false;
        for mut piece in pieces {
            let room = right - x;
            if piece.width() > room {
                is_cut = true;
                if room - piece.icon_width() < 40.0 {
                    let at = pos2(x - 4.0, rect.center().y);
                    ui.painter().text(at, egui::Align2::LEFT_CENTER, "…", regular(FONT), color);
                    break;
                }
                let text = piece.text.text().to_owned();
                piece.text = theme::fit_text(ui.painter(), &text, regular(FONT), color, room - piece.icon_width());
            }
            piece.paint(ui.painter(), pos2(x, rect.center().y), color);
            let next = x + piece.width() + 16.0;
            if response.hover_pos().is_some_and(|at| (x - 8.0..next - 8.0).contains(&at.x)) {
                pointed = piece.fact;
            }
            x = next;
            if is_cut {
                break;
            }
        }

        let is_open = enabled && self.cull_page.data.is_open;
        let c = rect.right_center() - vec2(17.0, 0.0);
        let bend = if is_open { -2.0 } else { 2.0 };
        let points = vec![c + vec2(-4.0, -bend), c + vec2(0.0, bend), c + vec2(4.0, -bend)];
        ui.painter().line(points, Stroke::new(1.3, color));
        theme::focus_ring(ui, &response, rect, 9);
        let name = "All data of the photo";
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, is_open, name));
        if response.clicked() {
            self.cull_page.data.toggle();
        }
        let what = self.settings.keys.tip(if is_open { "Show less" } else { "Show all photo data" }, Action::Data);
        response.on_hover_text(match pointed {
            Some(fact) => format!("{}\n{what}", fact.name()),
            None => what,
        });
    }

    /// The line while it is changed: every value can be dragged.
    fn edited_line(&mut self, ui: &mut Ui) {
        let Some(current) = self.cull.current else { return };
        let p = palette(ui.ctx());
        let photo = &self.cull.photos[current];
        let place = self.cull.place(current);
        let line = &self.settings.data_line;
        let pieces: Vec<Piece> =
            line.iter().filter_map(|fact| Piece::new(ui, *fact, photo, &place, p.text, true)).collect();

        // in as many rows as it takes, so that everything is in reach
        let width = ui.available_width();
        let mut rects = Vec::with_capacity(pieces.len());
        let (mut x, mut row) = (7.0, 0);
        for piece in &pieces {
            let size = piece.width() + 18.0;
            if x + size > width - 7.0 && x > 7.0 {
                (x, row) = (7.0, row + 1);
            }
            rects.push(Rect::from_min_size(pos2(x, 4.0 + row as f32 * ROW), vec2(size, ROW - 6.0)));
            x += size + 6.0;
        }
        let height = (row + 1) as f32 * ROW + 2.0;
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        rects.iter_mut().for_each(|r| *r = r.translate(rect.min.to_vec2()));

        let edge = Stroke::new(1.5, p.accent);
        ui.painter().rect(rect, 9, p.background, edge, egui::StrokeKind::Inside);
        if pieces.is_empty() {
            let at = rect.left_center() + vec2(12.0, 0.0);
            let text = "Drag something here from below";
            ui.painter().text(at, egui::Align2::LEFT_CENTER, text, regular(FONT), p.muted);
        }
        let data = &mut self.cull_page.data;
        for (piece, chip) in pieces.iter().zip(&rects) {
            let Some(fact) = piece.fact else { continue };
            let response = ui.interact(*chip, Id::unique(("data line", fact)), Sense::drag());
            let is_dragged = data.dragged.as_ref().is_some_and(|d| d.fact == fact);
            let is_hovered = response.hovered() && data.dragged.is_none();
            let fill = if is_hovered { p.raised } else { p.surface };
            ui.painter().rect(*chip, 7, fill, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            let mut painter = ui.painter().clone();
            painter.set_opacity(if is_dragged { 0.35 } else { 1.0 });
            piece.paint(&painter, chip.left_center() + vec2(9.0, 0.0), p.text);
            if response.drag_started() {
                data.dragged = Some(Dragged { fact, from_line: true });
            }
            response.on_hover_cursor(CursorIcon::Grab).on_hover_text(fact.name());
        }

        let Some(Dragged { fact, from_line }) = data.dragged else { return };
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let place = pointer.filter(|at| rect.expand2(vec2(10.0, 12.0)).contains(*at)).map(|at| {
            let row = |r: &Rect| ((r.center().y - rect.top()) / ROW) as i32;
            let at_row = (((at.y - rect.top()) / ROW) as i32).clamp(0, row_count(&rects, rect));
            rects.iter().filter(|r| row(r) < at_row || (row(r) == at_row && r.center().x < at.x)).count()
        });
        if ui.input(|i| i.pointer.any_down()) {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if let Some(place) = place {
                // where it will land
                let x_y = match (rects.get(place), place.checked_sub(1).and_then(|i| rects.get(i))) {
                    (Some(next), Some(before)) if before.top() == next.top() => (next.left() - 3.0, next.y_range()),
                    (Some(next), None) => (next.left() - 3.0, next.y_range()),
                    (_, Some(before)) => (before.right() + 3.0, before.y_range()),
                    (None, None) => (rect.left() + 7.0, rect.shrink(5.0).y_range()),
                };
                ui.painter().vline(x_y.0, x_y.1, Stroke::new(3.0, p.pick));
            }
            if let (Some(at), Some(piece)) =
                (pointer, Piece::new(ui, fact, photo, &self.cull.place(current), p.text, true))
            {
                let painter = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged fact")));
                let chip = Rect::from_min_size(at + vec2(12.0, 8.0), vec2(piece.width() + 18.0, ROW - 4.0));
                painter.rect(chip, 7, p.raised, Stroke::new(1.0, p.muted), egui::StrokeKind::Inside);
                piece.paint(&painter, chip.left_center() + vec2(9.0, 0.0), p.text);
                if from_line && place.is_none() {
                    let below = chip.left_bottom() + vec2(-10.0, 44.0);
                    theme::floating_note(&painter, below, "Let go to remove");
                }
            }
            return;
        }
        data.dragged = None;
        match place {
            Some(place) => put(&mut self.settings.data_line, fact, place),
            None if from_line => self.settings.data_line.retain(|f| *f != fact),
            None => {}
        }
    }

    /// Everything known about the photo.
    pub fn all_data(&mut self, ui: &mut Ui) {
        let Some(current) = self.cull.current else { return };
        let p = palette(ui.ctx());
        let photo = &self.cull.photos[current];
        let place = self.cull.place(current);
        let height = ui.max_rect().height() * 0.42;
        let line = &mut self.settings.data_line;
        let data = &mut self.cull_page.data;
        let frame = egui::Frame::new().fill(p.background).corner_radius(9);
        let shown = frame.inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
            if data.is_editing {
                editing_help(ui, line, &mut data.is_editing);
            }
            ScrollArea::vertical().id_salt("data").max_height(height).show(ui, |ui| {
                let columns = ((ui.available_width() + 18.0) / 200.0).floor().clamp(1.0, 4.0) as usize;
                ui.spacing_mut().item_spacing.x = 26.0;
                for row in PARTS.chunks(columns) {
                    ui.columns(columns, |cells| {
                        for (ui, (name, facts)) in cells.iter_mut().zip(row) {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(RichText::new(*name).font(bold(13.0)));
                            for fact in *facts {
                                let is_on_line = data.is_editing && line.contains(fact);
                                let response = fact_row(ui, *fact, photo, &place, data.is_editing, is_on_line);
                                if response.drag_started() {
                                    data.dragged = Some(Dragged { fact: *fact, from_line: false });
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        });
        if !data.is_editing {
            // beside the headings, where nothing else is
            let corner = shown.response.rect.right_top() + vec2(-8.0 - 64.0, 6.0);
            let rect = Rect::from_min_size(corner, vec2(64.0, 23.0));
            theme::area(ui, rect, theme::row_layout(), |ui| {
                let button = Btn::new("Edit").small().icon(Icon::Pencil).icon_size(12.0).height(23.0).width(64.0);
                if button.tip("Choose what the line above shows").show(ui).clicked() {
                    data.is_editing = true;
                }
            });
        }
    }
}

fn row_count(rects: &[Rect], area: Rect) -> i32 {
    rects.last().map_or(0, |r| ((r.center().y - area.top()) / ROW) as i32)
}

/// How to change the line, with the buttons to reset it and to finish.
fn editing_help(ui: &mut Ui, line: &mut Vec<Fact>, is_editing: &mut bool) {
    let p = palette(ui.ctx());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    theme::area(ui, row, theme::row_layout_right(), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if Btn::new("Done").small().look(Look::Primary).tip("Esc").show(ui).clicked() {
            *is_editing = false;
        }
        ui.add_enabled_ui(line[..] != USUAL, |ui| {
            let tip = "Back to what the line showed at first";
            if theme::icon_button_with(ui, Icon::Reset, tip, 28.0, false, false).clicked() {
                *line = USUAL.to_vec();
            }
        });
        let left = ui.available_rect_before_wrap();
        let text = "Drag what you want to see onto the line above. Drag it off the line to remove it.";
        let text = theme::fit_text(ui.painter(), text, regular(FONT), p.text, left.width() - 8.0);
        ui.painter().galley(left.left_center() - vec2(0.0, text.size().y / 2.0), text, p.text);
    });
}

fn fact_row(ui: &mut Ui, fact: Fact, photo: &Photo, place: &str, is_editing: bool, is_on_line: bool) -> egui::Response {
    let p = palette(ui.ctx());
    let fade = if is_on_line { 0.45 } else { 1.0 };
    let (key_color, color) = (p.muted.gamma_multiply(fade), p.text.gamma_multiply(fade));
    let width = ui.available_width();
    let name = if fact == Date && photo.meta.time.is_none() { "File date" } else { fact.name() };
    let key = ui.painter().layout_no_wrap(name.to_owned(), regular(12.5), key_color);
    let value = fact.value(photo, place);
    let room = (width - key.size().x - 20.0 - 12.0).max(40.0);
    let breaks = value.contains(['/', '\\']) && fact != Place;
    let mut job = egui::text::LayoutJob::simple(value, regular(12.5), color, room);
    job.halign = Align::Max;
    job.wrap.break_anywhere = breaks;
    let value = ui.painter().layout_job(job);
    let height = value.size().y.max(key.size().y);
    let sense = if is_editing { Sense::drag() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    if is_editing && response.hovered() {
        ui.painter().rect_filled(rect.expand2(vec2(6.0, 1.5)), 5, p.raised);
    }
    let middle = rect.top() + key.size().y / 2.0;
    if let Some(icon) = fact.icon(photo) {
        let at = Rect::from_center_size(pos2(rect.left() + 6.5, middle), Vec2::splat(13.0));
        icon.paint_lines(ui.painter(), at, key_color, 1.9);
    }
    ui.painter().galley(rect.min + vec2(20.0, 0.0), key, key_color);
    ui.painter().galley(rect.right_top(), value, color);
    if !is_editing {
        return response;
    }
    let tip = if is_on_line { "Already on the line. Drag it to move it." } else { "Drag it onto the line" };
    response.on_hover_cursor(CursorIcon::Grab).on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_move_along_the_line() {
        let mut line = USUAL.to_vec();
        put(&mut line, Lens, 1); // a new one
        assert_eq!(line[..3], [Name, Lens, Place]);
        put(&mut line, Name, 3); // to the right, before the third
        assert_eq!(line[..3], [Lens, Place, Name]);
        put(&mut line, Iso, 0);
        assert_eq!((line[0], line.len()), (Iso, 8));
        put(&mut line, Iso, 1); // stays where it is
        assert_eq!(line[0], Iso);
        line.push(Lens);
        repair(&mut line);
        assert_eq!(line.len(), 8);
    }

    #[test]
    fn every_fact_is_in_the_panel_once() {
        let mut all: Vec<Fact> = PARTS.iter().flat_map(|(_, facts)| facts.iter().copied()).collect();
        assert_eq!(all.len(), 29);
        repair(&mut all);
        assert_eq!(all.len(), 29);
    }
}
