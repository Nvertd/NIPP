//! The grid of photos, with its selection boxes.

use std::collections::HashSet;

use egui::{
    Color32, CornerRadius, Key, PointerButton, Pos2, Rect, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};

use crate::app::App;
use crate::cards::{self, Cards, Unit};
use crate::cull::Cull;
use crate::facts::count;
use crate::settings::Settings;
use crate::theme::palette;

/// The least between two photos beside each other.
const GAP: f32 = 12.0;
/// Room for what is around the photos at both sides.
const EDGE: f32 = 5.0;

/// What the grid shows and where, worked out only when something changed.
#[derive(Default)]
pub struct Grid {
    units: Vec<Unit>,
    made_for: Option<(u64, bool, bool, bool)>,
    columns: usize,
    rows_in_view: usize,
    offset: f32,
    /// What was last scrolled to.
    shown: Option<(usize, usize, usize)>,
    boxing: Option<Boxing>,
}

/// A selection box being drawn.
struct Boxing {
    /// Where it began, in the grid's own coordinates.
    start: Pos2,
    /// Whether touching a photo is enough to select it.
    touch: bool,
    base: HashSet<usize>,
    before: (Option<usize>, HashSet<usize>),
}

/// Sizes that depend on the width and the settings.
#[derive(Clone, Copy)]
struct Sizes {
    cell: Vec2,
    columns: usize,
    /// Between photos beside each other. The first and the last of a row
    /// always stand at the edges.
    gap: f32,
    top: f32,
    row: f32,
}

impl Sizes {
    fn new(width: f32, thumb: f32, tabs: bool) -> Sizes {
        let room = width - 2.0 * EDGE;
        let columns = (((room + GAP) / (thumb + GAP)) as usize).max(1);
        let gap = if columns > 1 { (room - columns as f32 * thumb) / (columns - 1) as f32 } else { GAP };
        let cell = vec2(thumb, (thumb / 1.5).round());
        let (top, row_gap) = if tabs { (19.0, 22.0) } else { (6.0, GAP) };
        Sizes { cell, columns, gap, top, row: cell.y + row_gap }
    }

    fn rect(&self, i: usize) -> Rect {
        let (column, row) = (i % self.columns, i / self.columns);
        let at = pos2((EDGE + column as f32 * (self.cell.x + self.gap)).round(), self.top + row as f32 * self.row);
        Rect::from_min_size(at, self.cell)
    }

    fn height(&self, units: usize) -> f32 {
        self.top + units.div_ceil(self.columns) as f32 * self.row
    }

    /// The unit whose space, with half of the gaps, holds this spot.
    fn unit_at(&self, at: Pos2, units: usize) -> Option<usize> {
        let column = ((at.x - EDGE + self.gap / 2.0) / (self.cell.x + self.gap)).floor();
        let row = ((at.y - self.top + GAP / 2.0) / self.row).floor();
        if column < 0.0 || row < 0.0 || column as usize >= self.columns {
            return None;
        }
        Some(row as usize * self.columns + column as usize).filter(|i| *i < units)
    }
}

/// What is under the mouse.
#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Photo(usize, usize), // unit and photo
    /// The marks above a stack.
    Stack(usize),
    /// The tab above a group.
    Group(usize),
    Nothing,
}

impl Grid {
    pub fn is_boxing(&self) -> bool {
        self.boxing.is_some()
    }

    fn update(&mut self, cull: &Cull, settings: &Settings) {
        let as_groups = cull.has_groups && settings.collapse_groups;
        let expanded = !as_groups && settings.grouping && !settings.collapse_stacks;
        let made_for = Some((cull.version, as_groups, expanded, settings.grouping));
        if self.made_for == made_for {
            return;
        }
        self.made_for = made_for;
        let whole = |photos: &Vec<usize>, is_group| Unit { photos: photos.clone(), stack: photos.clone(), is_group };
        self.units = if as_groups {
            cull.groups.iter().map(|g| whole(g, true)).collect()
        } else if expanded {
            let unit = |i: &usize| Unit { photos: vec![*i], stack: cull.stack_of(*i).to_vec(), is_group: false };
            cull.order.iter().map(unit).collect()
        } else {
            // in the order of the groups
            let is_first = |i: &&usize| cull.stack_of(**i)[0] == **i;
            cull.order.iter().filter(is_first).map(|i| whole(&cull.stack_of(*i).to_vec(), false)).collect()
        };
    }

    fn unit_of(&self, photo: usize) -> Option<usize> {
        self.units.iter().position(|u| u.photos.contains(&photo))
    }

    pub fn move_rows(&self, cull: &mut Cull, by: isize) {
        let Some(at) = cull.current.and_then(|c| self.unit_of(c)) else { return };
        let columns = self.columns.max(1);
        let last_row = (self.units.len() - 1) / columns;
        let row = (at / columns).saturating_add_signed(by).min(last_row);
        if row != at / columns {
            let to = (row * columns + at % columns).min(self.units.len() - 1);
            let photo = cull.entrance(&self.units[to].photos);
            cull.go(photo);
        }
    }

    pub fn move_pages(&self, cull: &mut Cull, by: isize) {
        self.move_rows(cull, by * self.rows_in_view.max(1) as isize);
    }
}

impl App {
    pub fn show_grid(&mut self, ui: &mut Ui, area: Rect) {
        let mut grid = std::mem::take(&mut self.cull_page.grid);
        grid.update(&self.cull, &self.settings);
        grid.rows_in_view = 1;
        let tabs = self.cull.has_groups && !self.settings.collapse_groups;
        let sizes = Sizes::new(area.width() - 10.0, self.settings.grid_thumb, tabs);
        grid.columns = sizes.columns;
        grid.rows_in_view = ((area.height() / sizes.row) as usize).max(1);

        // goes to the current photo when it changed or the photos moved
        let current = self.cull.current;
        let shown = current.map(|c| (c, sizes.columns, self.cull.order.len() + sizes.cell.x as usize * 100_000));
        let mut scroll_to = None;
        if shown != grid.shown && grid.boxing.is_none() {
            grid.shown = shown;
            if let Some(at) = current.and_then(|c| grid.unit_of(c)) {
                let rect = sizes.rect(at);
                let (above, below) = (rect.top() - sizes.top - 2.0, rect.bottom() + 8.0);
                let new = grid.offset.max(below - area.height()).min(above);
                scroll_to = (new != grid.offset).then_some(new.max(0.0));
            }
        }

        let mut scroll = ScrollArea::vertical()
            .id_salt("grid")
            .auto_shrink(false)
            .scroll_source(egui::containers::scroll_area::ScrollSource {
                drag: egui::containers::scroll_area::DragScroll::Never,
                ..Default::default()
            })
            .animated(false);
        if let Some(offset) = scroll_to {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let output = scroll.show_viewport(&mut child, |ui, view| {
            let height = sizes.height(grid.units.len()).max(area.height());
            let origin = ui.max_rect().min;
            ui.allocate_rect(Rect::from_min_size(origin, vec2(area.width() - 10.0, height)), Sense::hover());
            self.grid_content(ui, &mut grid, sizes, origin, view);
        });
        grid.offset = output.state.clamped_offset().y;
        self.cull_page.grid = grid;
    }

    fn grid_content(&mut self, ui: &mut Ui, grid: &mut Grid, sizes: Sizes, origin: Pos2, view: Rect) {
        let p = palette(ui.ctx());
        let visible = Rect::from_min_size(origin + view.min.to_vec2(), view.size());
        let response = ui.interact(visible, ui.scope_id().with("photos"), Sense::click_and_drag());
        let to_grid = |at: Pos2| at - origin.to_vec2();
        let tabs = self.cull.has_groups && !self.settings.collapse_groups;

        let spot = |cull: &Cull, units: &[Unit], at: Pos2| {
            // the tab reaches above its photo's space
            for (i, at) in [(at + vec2(0.0, 12.0), true), (at, false)].into_iter().filter_map(|(probe, tab)| {
                Some((sizes.unit_at(probe, units.len())?, if tab { Some(at) } else { None }))
            }) {
                let rect = sizes.rect(i);
                if let Some(at) = at {
                    let is_tab = tabs && has_tab(cull, &units[i]);
                    let tab = Rect::from_min_size(rect.min + vec2(-4.0, -17.0), vec2(48.0, 16.0));
                    if is_tab && tab.contains(at) {
                        return Spot::Group(i);
                    }
                }
            }
            let Some(i) = sizes.unit_at(at, units.len()) else { return Spot::Nothing };
            let (unit, rect) = (&units[i], sizes.rect(i));
            if unit.is_stack() && rect.contains(at) && at.y < rect.top() + cards::MARK_ROW {
                Spot::Stack(i)
            } else if cards::covered(unit, rect, true).contains(at) {
                Spot::Photo(i, cards::photo_at(unit, rect, at))
            } else {
                Spot::Nothing
            }
        };
        let pointed = match response.hover_pos() {
            Some(at) if grid.boxing.is_none() => spot(&self.cull, &grid.units, to_grid(at)),
            _ => Spot::Nothing,
        };

        // drawing: first what lies behind the photos, then the photos
        let first = ((view.top() - sizes.top) / sizes.row).floor().max(0.0) as usize * sizes.columns;
        let last = (((view.bottom() - sizes.top) / sizes.row).ceil().max(0.0) as usize + 1) * sizes.columns;
        let range = first.min(grid.units.len())..last.min(grid.units.len());
        let place = |i: usize| sizes.rect(i).translate(origin.to_vec2());
        let grouped = self.settings.grouping && !(self.cull.has_groups && self.settings.collapse_groups);
        if grouped {
            for i in range.clone() {
                let column = i % sizes.columns;
                let half = (sizes.gap / 2.0).ceil();
                let left = if column == 0 { 4.0 } else { half };
                let right = if column + 1 == sizes.columns { 4.0 } else { half };
                let around = place(i).expand2(vec2(0.0, 4.0));
                let space = Rect::from_min_max(around.min - vec2(left, 0.0), around.max + vec2(right, 0.0));
                let has_tab = tabs && has_tab(&self.cull, &grid.units[i]);
                band(ui, &self.cull, &grid.units[i], place(i), space, has_tab);
            }
        }
        let mut drawing = Cards {
            cull: &self.cull,
            loader: &mut self.loader,
            painter: ui.painter(),
            palette: p,
            in_grid: true,
            held: self.jobs.held(),
            gap: sizes.gap,
        };
        for i in range {
            let unit = &grid.units[i];
            let photo = match pointed {
                Spot::Photo(at, photo) if at == i => Some(photo),
                _ => None,
            };
            drawing.unit(unit, place(i), photo, pointed == Spot::Stack(i));
            if tabs && has_tab(&self.cull, unit) {
                let photos = self.cull.group_of(unit.photos[0]).len();
                cards::group_tab(ui.painter(), p, place(i), photos, pointed == Spot::Group(i));
            }
        }
        let tip = match pointed {
            Spot::Group(i) => {
                let n = self.cull.group_of(grid.units[i].photos[0]).len();
                Some(format!("Group, {n} photos of the same scene. Click to select it."))
            }
            Spot::Stack(i) if grid.units[i].is_group => {
                Some(format!("Group, {} photos. Click to select all of them.", grid.units[i].stack.len()))
            }
            Spot::Stack(i) => {
                let name = self.cull.found_stack(grid.units[i].stack[0]).kind.name();
                Some(format!("{name}, {}. Click to select it.", count(grid.units[i].stack.len(), "photo")))
            }
            _ => None,
        };
        let response = match tip {
            Some(tip) => response.on_hover_text_at_pointer(tip),
            None => response,
        };

        // clicking
        let modifiers = ui.input(|i| i.modifiers);
        if response.clicked() {
            match pointed {
                Spot::Photo(_, photo) => {
                    self.cull.click(photo, modifiers.shift, modifiers.command);
                    let plain = !modifiers.shift && !modifiers.command;
                    if response.double_clicked() && plain && self.settings.more.double_click {
                        self.set_photo_view(true);
                    }
                }
                Spot::Stack(i) => self.cull.select_all_of(&grid.units[i].stack),
                Spot::Group(i) => {
                    let group = self.cull.group_of(grid.units[i].photos[0]).to_vec();
                    self.cull.select_all_of(&group);
                }
                Spot::Nothing if !modifiers.shift && !modifiers.command => self.cull.deselect(false),
                Spot::Nothing => {}
            }
        }
        self.selection_box(ui, grid, &response, sizes, origin, visible);
    }

    fn selection_box(
        &mut self,
        ui: &mut Ui,
        grid: &mut Grid,
        response: &egui::Response,
        sizes: Sizes,
        origin: Pos2,
        visible: Rect,
    ) {
        let started = [(PointerButton::Primary, false), (PointerButton::Secondary, true)]
            .into_iter()
            .find(|(button, _)| response.drag_started_by(*button));
        if let Some((_, touch)) = started
            && let Some(start) = ui.input(|i| i.pointer.press_origin())
        {
            let selected = self.cull.selected.clone();
            grid.boxing = Some(Boxing {
                start: start - origin.to_vec2(),
                touch,
                base: if ui.input(|i| i.modifiers.command) { selected.clone() } else { HashSet::new() },
                before: (self.cull.current, selected),
            });
        }
        let Some(boxing) = &grid.boxing else { return };
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            (self.cull.current, self.cull.selected) = boxing.before.clone();
            self.cull.version += 1;
            grid.boxing = None;
            return;
        }
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            let area = Rect::from_two_pos(boxing.start, pointer - origin.to_vec2());
            let mut selected = boxing.base.clone();
            for (i, unit) in grid.units.iter().enumerate() {
                let rect = cards::covered(unit, sizes.rect(i), true);
                let hit = if boxing.touch { area.intersects(rect) } else { area.contains_rect(rect) };
                if hit {
                    selected.extend(&unit.photos);
                }
            }
            if selected != self.cull.selected {
                let stays = boxing.before.0.filter(|c| selected.contains(c));
                let first = self.cull.order.iter().find(|i| selected.contains(i)).copied();
                self.cull.current = stays.or(first).or(boxing.before.0);
                self.cull.selected = selected;
                self.cull.version += 1;
            }
            let edge = if pointer.y < visible.top() + 24.0 {
                10.0
            } else if pointer.y > visible.bottom() - 24.0 {
                -10.0
            } else {
                0.0
            };
            if edge != 0.0 {
                ui.scroll_with_delta(vec2(0.0, edge));
                ui.ctx().request_repaint();
            }
            draw_box(ui, area.translate(origin.to_vec2()).intersect(visible), boxing.touch);
        }
        if !ui.input(|i| i.pointer.any_down()) {
            grid.boxing = None;
        }
    }
}

/// Whether a tab for its group stands above this unit.
fn has_tab(cull: &Cull, unit: &Unit) -> bool {
    let group = cull.group_of(unit.photos[0]);
    group.len() > 1 && group[0] == unit.photos[0] && !cull.is_one_stack(group)
}

/// The background that connects the photos of a group.
fn band(ui: &Ui, cull: &Cull, unit: &Unit, place: Rect, space: Rect, has_tab: bool) {
    let group = cull.group_of(unit.photos[0]);
    if group.len() < 2 {
        return;
    }
    let is_first = group[0] == unit.photos[0];
    let is_last = group.last() == unit.photos.last();
    let mut rect = space;
    let mut corners = CornerRadius::ZERO;
    if is_first {
        rect.min.x = place.left() - 4.0;
        (corners.nw, corners.sw) = (if has_tab { 0 } else { 12 }, 12);
    }
    if is_last {
        rect.max.x = place.right() + 4.0;
        (corners.ne, corners.se) = (12, 12);
    }
    ui.painter().rect_filled(rect, corners, palette(ui.ctx()).line);
}

fn draw_box(ui: &Ui, rect: Rect, dashed: bool) {
    let accent = palette(ui.ctx()).accent;
    let [r, g, b, _] = accent.to_array();
    ui.painter().rect_filled(rect, 2, Color32::from_rgba_unmultiplied(r, g, b, 41));
    let stroke = Stroke::new(1.5, accent);
    if dashed {
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        ui.painter().extend(Shape::dashed_line(&corners, stroke, 6.0, 4.0));
    } else {
        ui.painter().rect_stroke(rect, 2, stroke, StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_and_spaces_agree() {
        let sizes = Sizes::new(1100.0, 205.0, true);
        assert_eq!(sizes.columns, 5);
        for i in 0..23 {
            let rect = sizes.rect(i);
            assert!(rect.left() >= 5.0 && rect.right() <= 1095.0);
            assert_eq!(sizes.unit_at(rect.center(), 23), Some(i));
        }
        // the outer ones stand at the edges
        assert_eq!((sizes.rect(0).left(), sizes.rect(4).right()), (5.0, 1095.0));
        assert_eq!(sizes.unit_at(sizes.rect(23).center(), 23), None);
        assert_eq!(Sizes::new(100.0, 205.0, false).columns, 1);
    }
}
