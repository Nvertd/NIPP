//! Photos as small pictures, and stacks as overlapping ones, for the grid
//! and the filmstrip.

use egui::{Align2, Color32, CornerRadius, Painter, Pos2, Rect, Shadow, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::cull::Cull;
use crate::group::Kind;
use crate::icons::{Icon, paint_star};
use crate::loader::{Loader, Size, WHOLE, paint_texture};
use crate::marks::Flag;
use crate::photo::Photo;
use crate::theme::{self, Palette, bold};

/// Height of the row with the marks above stacks.
pub const MARK_ROW: f32 = 14.0;
/// In the filmstrip a stack is this many photos wide ...
const STRIP_WIDTH: f32 = 1.2;
/// ... until its photos overlap by this much. After that it gets wider.
const MOST_OVERLAP: f32 = 0.96;
const SMALL_PIXELS: f32 = 520.0;

/// What takes one space: a photo, or a stack or group lying overlapped.
#[derive(Clone, Debug)]
pub struct Unit {
    pub photos: Vec<usize>,
    /// The stack the photos belong to. It has more photos than the unit when
    /// stacks are expanded.
    pub stack: Vec<usize>,
    /// Whether this is a whole group instead of a stack.
    pub is_group: bool,
}

impl Unit {
    pub fn is_stack(&self) -> bool {
        self.stack.len() > 1
    }
}

/// Where the photos of a stack are within its space.
struct Fan {
    card: Vec2,
    /// How far each photo is moved from the one before.
    edge: f32,
    left: f32,
    /// Only every so many edges are drawn, so that they stay apart.
    every: usize,
}

impl Fan {
    fn new(unit: &Unit, rect: Rect, in_grid: bool) -> Fan {
        let card = vec2((rect.height() - MARK_ROW) * 1.5, rect.height() - MARK_ROW);
        let others = unit.photos.len() - 1;
        let edge = if others == 0 { 0.0 } else { (rect.width() - card.x) / others as f32 };
        Fan {
            card,
            edge,
            left: if others == 0 { (rect.width() - card.x) / 2.0 } else { 0.0 },
            every: if in_grid && others > 0 { (3.5 / edge).ceil().max(1.0) as usize } else { 1 },
        }
    }

    fn rect(&self, space: Rect, i: usize) -> Rect {
        let left = space.left() + self.left + i as f32 * self.edge;
        Rect::from_min_size(pos2(left, space.top() + MARK_ROW), self.card)
    }
}

/// How wide a unit is in the filmstrip.
pub fn strip_width(unit: &Unit, height: f32, has_marks: bool) -> f32 {
    let card = (height - if has_marks { MARK_ROW } else { 0.0 }) * 1.5;
    let others = unit.photos.len() - 1;
    if others == 0 {
        return card;
    }
    let edge = (card * (STRIP_WIDTH - 1.0) / others as f32).max(card * (1.0 - MOST_OVERLAP));
    card + others as f32 * edge
}

/// The photo of a unit at a spot. The space is divided evenly, so the mouse
/// travels the same distance to each.
pub fn photo_at(unit: &Unit, rect: Rect, at: Pos2) -> usize {
    let part = ((at.x - rect.left()) / rect.width()).clamp(0.0, 0.9999);
    unit.photos[(part * unit.photos.len() as f32) as usize]
}

/// The part of its space that a unit's photos cover.
pub fn covered(unit: &Unit, rect: Rect, in_grid: bool) -> Rect {
    if !unit.is_stack() {
        return rect;
    }
    let fan = Fan::new(unit, rect, in_grid);
    fan.rect(rect, 0).union(fan.rect(rect, unit.photos.len() - 1))
}

/// Where a group in the strip at the right shows that some of its photos are
/// marked.
pub fn reviewed_chip(group: Rect) -> Rect {
    Rect::from_min_size(group.right_top() + vec2(-17.0, 2.0), Vec2::splat(15.0))
}

pub struct Cards<'a> {
    pub cull: &'a Cull,
    pub loader: &'a mut Loader,
    pub painter: &'a Painter,
    pub palette: &'static Palette,
    pub in_grid: bool,
    /// Photos that a job is busy with. They can't be marked.
    pub held: &'a std::collections::HashSet<usize>,
    /// The space between units.
    pub gap: f32,
}

struct Style {
    name: bool,
    fill: bool,
    radius: u8,
    /// Size of the keep or reject mark and its distance from the corner.
    flag: Option<(f32, f32)>,
    stars: bool,
    small: bool,
}

impl Cards<'_> {
    /// Draws a unit into its space. `pointed` is the photo under the mouse.
    pub fn unit(&mut self, unit: &Unit, rect: Rect, pointed: Option<usize>, mark_pointed: bool) {
        if !unit.is_stack() {
            let style = Style {
                name: self.in_grid,
                fill: !self.in_grid,
                radius: if self.in_grid { 10 } else { 8 },
                flag: Some(if self.in_grid { (24.0, 7.0) } else { (18.0, 4.0) }),
                stars: true,
                small: !self.in_grid,
            };
            return self.card(unit.photos[0], rect, &style);
        }
        let fan = Fan::new(unit, rect, self.in_grid);
        let place = |photo: usize| unit.photos.iter().position(|i| *i == photo);
        let resting = self.cull.current.filter(|_| !self.cull.selected.is_empty()).and_then(place).unwrap_or(0);
        let open = pointed.and_then(place).unwrap_or(resting);
        let last = unit.photos.len() - 1;
        let mut order: Vec<usize> =
            (0..=last).filter(|i| i % fan.every == 0 || *i == open || *i == resting || *i == last).collect();
        order.sort_by_key(|i| std::cmp::Reverse(i.abs_diff(open)));
        for i in order {
            let card = fan.rect(rect, i);
            let shadow = Shadow { offset: [0, 0], blur: 7, spread: 0, color: Color32::from_black_alpha(0x70) };
            self.painter.add(shadow.as_shape(card, 8));
            let is_open = i == open;
            let style = Style {
                name: self.in_grid && is_open,
                fill: !self.in_grid || !is_open,
                radius: 8,
                flag: is_open.then_some((18.0, 4.0)),
                stars: is_open,
                small: !self.in_grid,
            };
            let outline = Stroke::new(if self.in_grid { 1.5 } else { 1.0 }, self.palette.surface);
            self.painter.rect_stroke(card, 8, outline, StrokeKind::Outside);
            self.card(unit.photos[i], card, &style);
        }
        self.stack_mark(unit, rect, mark_pointed);
    }

    /// The line above a stack, with its kind and how many photos it has.
    fn stack_mark(&self, unit: &Unit, rect: Rect, pointed: bool) {
        let p = self.palette;
        let is_first = unit.photos[0] == unit.stack[0];
        let is_last = unit.photos.last() == unit.stack.last();
        // goes on across the space to the next photo of the stack
        let right = if is_last { rect.right() - 1.0 } else { rect.right() + self.gap + 1.0 };
        let (left, top, bottom) = (rect.left() + 1.0, rect.top() + 6.0, rect.top() + 12.0);
        let mut line = Vec::new();
        if is_first {
            line.extend([pos2(left, bottom), pos2(left, top + 3.0), pos2(left + 1.0, top + 1.0)]);
        }
        line.extend([pos2(if is_first { left + 3.0 } else { rect.left() - 1.0 }, top), pos2(right - 3.0, top)]);
        if is_last {
            line.extend([pos2(right - 1.0, top + 1.0), pos2(right, top + 3.0), pos2(right, bottom)]);
        } else {
            line.push(pos2(right, top));
        }
        self.painter.line(line, Stroke::new(2.0, p.accent));
        if !is_first {
            return;
        }

        let fill = if pointed || self.cull.is_selected_whole(&unit.stack) {
            p.line
        } else if self.in_grid && !unit.is_group {
            p.background
        } else {
            p.surface
        };
        let icon = self.icon_of(&unit.stack, unit.is_group);
        let mut x = rect.left() + 10.0;
        let count = self.painter.layout_no_wrap(unit.stack.len().to_string(), bold(11.5), p.text);
        let chip = Rect::from_min_size(pos2(x, rect.top() - 0.5), vec2(count.size().x + 25.0, 13.0));
        self.painter.rect_filled(chip, 4, fill);
        let at = Rect::from_center_size(chip.left_center() + vec2(10.5, 0.0), Vec2::splat(13.0));
        icon.paint(self.painter, at, p.accent);
        self.painter.galley(pos2(chip.left() + 21.0, chip.center().y - count.size().y / 2.0), count, p.text);
        x = chip.right() + 5.0;

        let (kept, rejected) = self.cull.tally(&unit.stack);
        if kept + rejected == 0 || (self.in_grid && rect.width() <= 150.0) {
            return;
        }
        let parts: Vec<_> = [(kept, Icon::Check, p.keep), (rejected, Icon::Cross, p.reject)]
            .into_iter()
            .filter(|(n, ..)| *n > 0)
            .map(|(n, icon, color)| (self.painter.layout_no_wrap(n.to_string(), bold(11.5), p.text), icon, color))
            .collect();
        let width: f32 = parts.iter().map(|(n, ..)| n.size().x + 21.0).sum::<f32>() + 2.0;
        let chip = Rect::from_min_size(pos2(x, chip.top()), vec2(width, 13.0));
        self.painter.rect_filled(chip, 4, fill);
        let mut x = chip.left() + 4.0;
        for (n, icon, color) in parts {
            let at = Rect::from_center_size(pos2(x + 6.0, chip.center().y), Vec2::splat(12.0));
            icon.paint_lines(self.painter, at, color, 3.5);
            let next = x + 21.0 + n.size().x;
            self.painter.galley(pos2(x + 15.0, chip.center().y - n.size().y / 2.0), n, p.text);
            x = next;
        }
    }

    pub fn icon_of(&self, photos: &[usize], is_group: bool) -> Icon {
        if is_group && !self.cull.is_one_stack(photos) {
            return Icon::Scene;
        }
        kind_icon(self.cull.found_stack(photos[0]).kind)
    }

    /// The first photo that is kept stands for its group.
    pub fn cover_of(&self, group: &[usize]) -> usize {
        let is_kept = |i: &&usize| self.cull.photos[**i].marks.flag == Some(Flag::Keep);
        *group.iter().find(is_kept).unwrap_or(&group[0])
    }

    /// A group in the strip at the right.
    pub fn group(&mut self, group: &[usize], rect: Rect) {
        let p = self.palette;
        let many = group.len() > 1;
        if many {
            let behind = rect.translate(vec2(4.0, -4.0)).shrink(0.5);
            self.painter.rect_stroke(behind, 7, Stroke::new(1.0, p.muted), StrokeKind::Inside);
            self.painter.rect_filled(rect.expand(1.0), 8, p.surface);
        }
        let photo = self.cover_of(group);
        let flag = (!many).then_some((18.0, 4.0));
        let style = Style { name: false, fill: true, radius: 7, flag, stars: true, small: true };
        self.card_with(photo, rect, &style, !many);
        if many {
            let count = self.painter.layout_no_wrap(group.len().to_string(), bold(11.5), Color32::WHITE);
            let chip = Rect::from_min_size(rect.min + Vec2::splat(2.0), vec2(count.size().x + 21.0, 15.0));
            self.painter.rect_filled(chip, 5, Color32::from_black_alpha(0xb8));
            let at = Rect::from_center_size(chip.left_center() + vec2(9.0, 0.0), Vec2::splat(12.0));
            self.icon_of(group, true).paint(self.painter, at, Color32::WHITE);
            let at = pos2(chip.left() + 17.5, chip.center().y - count.size().y / 2.0);
            self.painter.galley(at, count, Color32::WHITE);
            if self.cull.count_marked(group) > 0 {
                let chip = reviewed_chip(rect);
                self.painter.rect_filled(chip, 5, Color32::from_black_alpha(0xb8));
                let yellow = Color32::from_rgb(0xfb, 0xc0, 0x2d);
                Icon::Pencil.paint_lines(self.painter, chip.shrink(2.0), yellow, 2.4);
            }
        }
        if self.cull.current.is_some_and(|c| group.contains(&c)) {
            self.painter.rect_stroke(rect, 7, Stroke::new(3.0, p.pick), StrokeKind::Outside);
        }
    }

    fn card(&mut self, id: usize, rect: Rect, style: &Style) {
        self.card_with(id, rect, style, true);
        let p = self.palette;
        let selected = &self.cull.selected;
        let color = if self.cull.current == Some(id) && !selected.is_empty() {
            p.pick
        } else if selected.len() > 1 && selected.contains(&id) {
            p.accent
        } else {
            return;
        };
        self.painter.rect_stroke(rect, style.radius, Stroke::new(3.0, color), StrokeKind::Outside);
    }

    fn card_with(&mut self, id: usize, rect: Rect, style: &Style, fades: bool) {
        let photo = &self.cull.photos[id];
        let p = self.palette;
        let radius = CornerRadius::same(style.radius);
        self.painter.rect_filled(rect, radius, p.stage);
        self.loader.want(id, photo, Size::Small, 2);
        let is_large = rect.width() * self.painter.pixels_per_point() > SMALL_PIXELS;
        let sharp = is_large && !style.fill && self.loader.want(id, photo, Size::Screen, 4);
        let tint = if fades && photo.marks.flag == Some(Flag::Reject) {
            Color32::WHITE.gamma_multiply(0.35)
        } else {
            Color32::WHITE
        };
        if style.fill {
            cover(self.painter, self.loader, id, photo, rect, radius, tint);
        } else {
            let shown = fit(photo, rect);
            let radius = if shown.size().x < rect.width() - 2.0 { CornerRadius::ZERO } else { radius };
            if !(sharp && self.loader.paint_screen(self.painter, id, shown, radius, tint)) {
                contain(self.painter, self.loader, id, photo, rect, radius, tint);
            }
        }

        let marks = &photo.marks;
        if let (Some((size, inset)), Some(flag)) = (style.flag, marks.flag) {
            let center = pos2(rect.right() - inset - size / 2.0, rect.top() + inset + size / 2.0);
            let (icon, color) = match flag {
                Flag::Keep => (Icon::Check, Color32::from_rgb(0x23, 0xa4, 0x55)),
                Flag::Reject => (Icon::Cross, Color32::from_rgb(0xd5, 0x39, 0x3f)),
            };
            self.painter.circle_filled(center, size / 2.0, color);
            let at = Rect::from_center_size(center, Vec2::splat(size * 0.62));
            icon.paint_lines(self.painter, at, Color32::WHITE, 3.0);
        }
        if style.flag.is_some() && self.held.contains(&id) {
            let (size, inset) = if style.small { (18.0, 4.0) } else { (22.0, 6.0) };
            let taken = if marks.flag.is_some() { size + 5.0 } else { 0.0 };
            let center = pos2(rect.right() - inset - size / 2.0 - taken, rect.top() + inset + size / 2.0);
            self.painter.circle_filled(center, size / 2.0, Color32::from_black_alpha(0xb8));
            let at = Rect::from_center_size(center, Vec2::splat(size * 0.62));
            Icon::Lock.paint_lines(self.painter, at, Color32::WHITE, 2.6);
        }
        let has_tag = style.stars && (marks.stars > 0 || marks.tag.is_some());
        if has_tag {
            self.stars_and_tag(photo, rect, style.small);
        }
        if style.name {
            // which card or folder it is from
            let badge = if self.cull.is_mixed() { 18.0 } else { 0.0 };
            if badge > 0.0 {
                let at = Rect::from_min_size(rect.left_bottom() + vec2(3.0, -19.0), Vec2::splat(16.0));
                crate::home::paint_badge(self.painter, at, &photo.place.badge, photo.place.color());
            }
            let room = rect.width() - if has_tag { 52.0 } else { 6.0 } - 8.0 - badge;
            let name = theme::fit_text(self.painter, &photo.title(), bold(12.0), Color32::WHITE, room);
            let size = vec2(name.size().x + 8.0, 16.0);
            let chip = Rect::from_min_size(rect.left_bottom() + vec2(3.0 + badge, -3.0 - size.y), size);
            self.painter.rect_filled(chip, 5, Color32::from_black_alpha(0xaa));
            self.painter.galley(chip.center() - name.size() / 2.0, name, Color32::WHITE);
        }
    }

    fn stars_and_tag(&self, photo: &Photo, rect: Rect, small: bool) {
        let (inset, height, font) = if small { (2.0, 14.0, 11.0) } else { (3.0, 16.0, 12.0) };
        let yellow = Color32::from_rgb(0xfb, 0xc0, 0x2d);
        let marks = &photo.marks;
        let stars = (marks.stars > 0).then(|| self.painter.layout_no_wrap(marks.stars.to_string(), bold(font), yellow));
        let tag_width = if marks.tag.is_some() { 11.0 } else { 0.0 };
        let gap = if marks.tag.is_some() && stars.is_some() { 3.0 } else { 0.0 };
        let width = 6.0 + tag_width + gap + stars.as_ref().map_or(0.0, |s| s.size().x + 12.0);
        let chip = Rect::from_min_size(rect.right_bottom() - vec2(inset + width, inset + height), vec2(width, height));
        self.painter.rect_filled(chip, 5, Color32::from_black_alpha(0xb8));
        let mut x = chip.left() + 3.0;
        if let Some(tag) = marks.tag {
            let dot = Rect::from_min_size(pos2(x, chip.center().y - 5.5), Vec2::splat(11.0));
            self.painter.rect_filled(dot, 3, tag.color());
            x += 11.0 + gap;
        }
        if let Some(stars) = stars {
            paint_star(self.painter, Rect::from_center_size(pos2(x + 5.5, chip.center().y), Vec2::splat(11.0)), yellow);
            self.painter.galley(pos2(x + 12.0, chip.center().y - stars.size().y / 2.0), stars, yellow);
        }
    }
}

pub fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Single => Icon::Photo,
        Kind::Burst => Icon::Stack,
        Kind::Bracket => Icon::Bracket,
    }
}

/// The largest the photo can be within `rect`, in its middle.
pub fn fit(photo: &Photo, rect: Rect) -> Rect {
    let aspect = photo.aspect();
    let size = if rect.width() / rect.height() > aspect {
        vec2(rect.height() * aspect, rect.height())
    } else {
        vec2(rect.width(), rect.width() / aspect)
    };
    // a hair narrower than the space still counts as filling it
    let size = vec2(
        if rect.width() - size.x < 1.5 { rect.width() } else { size.x },
        if rect.height() - size.y < 1.5 { rect.height() } else { size.y },
    );
    Rect::from_center_size(rect.center(), size)
}

fn no_picture(painter: &Painter, photo: &Photo, rect: Rect) {
    let p = theme::palette(painter.ctx());
    let size = (rect.height() * 0.3).clamp(12.0, 60.0);
    let icon = if photo.problem.is_some() { Icon::Warning } else { Icon::Photo };
    icon.paint(painter, Rect::from_center_size(rect.center(), Vec2::splat(size)), p.muted);
}

/// The whole photo within `rect`, from a small picture.
fn contain(
    painter: &Painter,
    loader: &mut Loader,
    id: usize,
    photo: &Photo,
    rect: Rect,
    radius: CornerRadius,
    tint: Color32,
) {
    match loader.small(id, photo) {
        Some(texture) => paint_texture(painter, texture.id(), fit(photo, rect), WHOLE, radius, tint),
        None => no_picture(painter, photo, rect),
    }
}

/// The middle of the photo, filling `rect`.
fn cover(
    painter: &Painter,
    loader: &mut Loader,
    id: usize,
    photo: &Photo,
    rect: Rect,
    radius: CornerRadius,
    tint: Color32,
) {
    let Some(texture) = loader.small(id, photo) else { return no_picture(painter, photo, rect) };
    let (space, picture) = (rect.width() / rect.height(), texture.aspect_ratio());
    let part = if picture > space { vec2(space / picture, 1.0) } else { vec2(1.0, picture / space) };
    let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
    paint_texture(painter, texture.id(), rect, uv, radius, tint);
}

pub fn paint_cover(painter: &Painter, loader: &mut Loader, id: usize, photo: &Photo, rect: Rect, radius: CornerRadius) {
    cover(painter, loader, id, photo, rect, radius, Color32::WHITE);
}

/// The whole photo within `rect`, from the best picture there is.
pub fn paint_large(painter: &Painter, loader: &mut Loader, id: usize, photo: &Photo, rect: Rect, radius: u8) {
    let shown = fit(photo, rect);
    let radius = if shown.width() < rect.width() - 2.0 { 0 } else { radius };
    if !loader.paint_screen(painter, id, shown, radius, Color32::WHITE) {
        contain(painter, loader, id, photo, rect, radius.into(), Color32::WHITE);
    }
}

/// The tab above the first photo of a group. Returns where it is.
pub fn group_tab(painter: &Painter, p: &Palette, space: Rect, count: usize, pointed: bool) -> Rect {
    let color = if pointed { p.text } else { p.muted };
    let text = painter.layout_no_wrap(count.to_string(), bold(11.5), color);
    let size = vec2(text.size().x + 30.0, 14.0);
    let rect = Rect::from_min_size(space.min + vec2(-4.0, -17.0), size);
    painter.rect_filled(rect, CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }, p.line);
    let icon = Rect::from_center_size(rect.left_center() + vec2(12.5, 0.5), Vec2::splat(13.0));
    Icon::Scene.paint(painter, icon, p.pick);
    painter.text(rect.left_center() + vec2(23.0, 0.0), Align2::LEFT_CENTER, count, bold(11.5), color);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(n: usize) -> Unit {
        Unit { photos: (0..n).collect(), stack: (0..n).collect(), is_group: false }
    }

    #[test]
    fn a_stack_never_leaves_its_space() {
        let rect = Rect::from_min_size(pos2(50.0, 10.0), vec2(205.0, 137.0));
        for n in [1, 2, 7, 60] {
            let covered = covered(&Unit { stack: vec![0; 60], ..unit(n) }, rect, true);
            assert!(rect.expand(0.01).contains_rect(covered), "{n}");
        }
        // the photo pointed at is the one that lies there once it is open
        let stack = unit(7);
        let fan = Fan::new(&stack, rect, true);
        for x in 0..205 {
            let at = pos2(rect.left() + x as f32, rect.center().y);
            assert!(fan.rect(rect, photo_at(&stack, rect, at)).contains(at), "{x}");
        }
    }

    #[test]
    fn stacks_in_the_filmstrip_widen_only_when_needed() {
        let photo = strip_width(&unit(1), 114.0, true);
        assert_eq!(photo, 150.0);
        assert!((strip_width(&unit(6), 114.0, true) - 180.0).abs() < 0.01);
        assert!((strip_width(&unit(21), 114.0, true) - 270.0).abs() < 0.01);
    }
}
