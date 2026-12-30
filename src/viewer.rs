//! One photo, fitted to the space or magnified.

use std::time::{Duration, Instant};

use egui::{CursorIcon, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, vec2};
use serde::{Deserialize, Serialize};

use crate::cards;
use crate::cull::Cull;
use crate::loader::{Loader, Size};
use crate::marks::Flag;
use crate::theme::{self, palette};

/// Screen pixels per photo pixel.
const MAX_SCALE: f32 = 8.0;
/// How long a photo has to be in view before its full size is loaded ahead.
const LINGER: Duration = Duration::from_millis(250);

/// Previews made ready to show around the photo in view, within its group.
const READY: usize = 36;
/// Groups to either side of which the photo they open with is loaded.
const GROUPS_AHEAD: isize = 3;

/// Where on the photo magnifying goes when it is switched on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Target {
    #[default]
    Pointer,
    /// Column and row, from 0 at the left and top to 2.
    Spot(u8, u8),
}

/// How far the view is magnified.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    /// Screen pixels per photo pixel; 1 is 100%.
    pub scale: f32,
    /// The spot in the middle of the view, 0 to 1 across the photo.
    pub center: Vec2,
}

impl Zoom {
    /// The zoom at `scale` that has `spot` of the photo at `offset` screen
    /// pixels from the middle of the view.
    fn around(spot: Vec2, offset: Vec2, scale: f32, photo: Vec2) -> Zoom {
        Zoom { scale, center: spot - offset / (photo * scale) }
    }

    /// Moves the view back over the photo, if it went past an edge. `view`
    /// is in screen pixels.
    fn clamped(self, view: Vec2, photo: Vec2) -> Zoom {
        let half = view / (photo * self.scale) / 2.0;
        let clamp = |center: f32, half: f32| if half >= 0.5 { 0.5 } else { center.clamp(half, 1.0 - half) };
        Zoom { center: vec2(clamp(self.center.x, half.x), clamp(self.center.y, half.y)), ..self }
    }
}

/// While the mouse is held to magnify, the view glides the way the mouse went
/// from where it was pressed. Distances are in points.
mod glide {
    use egui::Vec2;

    /// Up to here nothing moves.
    const STILL: f32 = 24.0;
    /// Points a second for each point further away ...
    const GAIN: f32 = 7.0;
    /// ... and how much that grows further away.
    const MORE: f32 = 0.012;
    const FASTEST: f32 = 3600.0;
    /// -1 would turn the direction around.
    const WAY: f32 = 1.0;

    pub fn speed(moved: Vec2) -> Vec2 {
        let past = moved.length() - STILL;
        if past <= 0.0 {
            return Vec2::ZERO;
        }
        moved.normalized() * WAY * (past * (GAIN + past * MORE)).min(FASTEST)
    }
}

#[derive(Default)]
pub struct Viewer {
    pub zoom: Option<Zoom>,
    /// Where the mouse was pressed to magnify while it is held.
    held: Option<Pos2>,
    /// The part of the screen it was pressed in, if there are several.
    held_in: usize,
    /// Where something else lies on the photo that can be dragged.
    pub covered: Option<Rect>,
    shown: Option<(usize, Instant)>,
    view: Option<View>,
}

/// How the photo was last shown.
#[derive(Clone, Copy)]
struct View {
    frame: Rect,
    /// Where the photo is within the frame when it is not magnified.
    fitted: Rect,
    /// In its own pixels.
    photo: Vec2,
    pixels_per_point: f32,
}

impl Viewer {
    pub fn show(&mut self, ui: &mut Ui, frame: Rect, cull: &Cull, loader: &mut Loader, magnify: f32) {
        let Some(id) = cull.current else { return };
        let photo = &cull.photos[id];
        let size = vec2(photo.meta.width.max(1) as f32, photo.meta.height.max(1) as f32);
        let points = ui.ctx().pixels_per_point();
        if self.shown.is_none_or(|(shown, _)| shown != id) {
            // the magnified spot stays the same from photo to photo
            self.shown = Some((id, Instant::now()));
        }

        let fitted = cards::fit(photo, frame);
        self.view = Some(View { frame, fitted, photo: size, pixels_per_point: points });
        self.input(ui, frame, fitted, size, magnify, 0);

        let painter = ui.painter().with_clip_rect(frame.intersect(ui.clip_rect()));
        let view = frame.size() * points;
        let rect = match &mut self.zoom {
            None => fitted,
            Some(zoom) => {
                *zoom = zoom.clamped(view, size);
                let shown = size * zoom.scale / points;
                // on whole screen pixels, so that 100% is not blurred
                let corner = (frame.center() - zoom.center * shown).to_vec2() * points;
                Rect::from_min_size((corner.round() / points).to_pos2(), shown)
            }
        };
        self.load(ui, cull, loader, id, rect.width() * points);

        let radius = if self.zoom.is_some() { 0 } else { 6 };
        cards::paint_large(&painter, loader, id, photo, rect, radius);
        let needs_full = loader.needs_full(id, &photo.meta, rect.width() * points);
        if needs_full {
            loader.paint_full(&painter, id, rect);
        }
        if let Some(flag) = photo.marks.flag {
            let p = palette(ui.ctx());
            let color = if flag == Flag::Keep { p.keep } else { p.reject };
            let edge = rect.intersect(frame);
            painter.rect_stroke(edge, 4, Stroke::new(3.0, color), StrokeKind::Inside);
        }

        let corner = frame.left_bottom();
        if let Some(why) = &photo.problem {
            theme::floating_note(&painter, corner, &format!("This file can't be opened: {why}"));
        } else if let Some(why) = loader.problem(id, Size::Screen) {
            theme::floating_note(&painter, corner, &format!("This photo can't be shown: {why}"));
        } else if self.zoom.is_some() && needs_full && !loader.has_full(id) {
            match loader.problem(id, Size::Full) {
                Some(why) => theme::floating_note(&painter, corner, &format!("Magnified from the preview: {why}")),
                None => theme::floating_note(&painter, corner, "Loading full resolution ..."),
            }
        }
    }

    /// Asks for this photo, then for the ones around it, nearest first: the
    /// rest of its group, and then the first of the groups next to it.
    fn load(&self, ui: &Ui, cull: &Cull, loader: &mut Loader, id: usize, pixels_wide: f32) {
        let photo = &cull.photos[id];
        loader.want(id, photo, Size::Screen, 0);
        let since = self.shown.map_or(Duration::ZERO, |(_, since)| since.elapsed());
        let lingers = since >= LINGER;
        if !lingers {
            ui.ctx().request_repaint_after(LINGER - since);
        }
        let mut full_ready = false;
        if self.zoom.is_some() || lingers {
            let urgency = if loader.needs_full(id, &photo.meta, pixels_wide) { 1 } else { 4 };
            full_ready = loader.want(id, photo, Size::Full, urgency);
        }

        let (group, others) = cull.around(id, GROUPS_AHEAD);
        let (near, far) = group.split_at(group.len().min(READY));
        for (i, next) in near.iter().chain(&others).enumerate() {
            let urgency = if i < 4 { 3 } else { 5 };
            loader.want(*next, &cull.photos[*next], Size::Screen, urgency);
        }
        loader.read_ahead(far.iter().map(|i| (*i, &cull.photos[*i])), 6);
        if full_ready && let Some(next) = near.iter().chain(&others).next() {
            loader.want(*next, &cull.photos[*next], Size::Full, 7);
        }
    }

    /// For photos that are painted by others, in one of several parts of the
    /// screen with the same view. Returns where the photo goes. `size` is in
    /// its own pixels.
    pub fn place(&mut self, ui: &mut Ui, pane: usize, frame: Rect, size: Vec2, magnify: f32) -> Rect {
        let points = ui.ctx().pixels_per_point();
        let scale = (frame.width() / size.x).min(frame.height() / size.y);
        let fitted = Rect::from_center_size(frame.center(), size * scale);
        let is_under = ui.input(|i| i.pointer.hover_pos()).is_some_and(|at| frame.contains(at));
        if pane == 0 || is_under {
            self.view = Some(View { frame, fitted, photo: size, pixels_per_point: points });
        }
        ui.push_id(pane, |ui| self.input(ui, frame, fitted, size, magnify, pane));
        let Some(zoom) = &mut self.zoom else { return fitted };
        *zoom = zoom.clamped(frame.size() * points, size);
        let shown = size * zoom.scale / points;
        let corner = (frame.center() - zoom.center * shown).to_vec2() * points;
        Rect::from_min_size((corner.round() / points).to_pos2(), shown)
    }

    fn input(&mut self, ui: &Ui, frame: Rect, fitted: Rect, photo: Vec2, magnify: f32, pane: usize) {
        let points = ui.ctx().pixels_per_point();
        let fit_scale = fitted.width() * points / photo.x;
        let response = ui.interact(frame, ui.scope_id().with("photo"), Sense::click_and_drag());
        let view = frame.size() * points;
        let offset = |pointer: Pos2| (pointer - frame.center()) * points;
        // the zoom at `scale` with the same spot under the pointer
        let zoomed = |now: Option<Zoom>, pointer: Pos2, scale: f32| {
            let now = now.unwrap_or(Zoom { scale: fit_scale, center: Vec2::splat(0.5) });
            let spot = now.center + offset(pointer) / (photo * now.scale);
            let is_larger = scale > fit_scale * 1.001;
            is_larger.then(|| Zoom::around(spot, offset(pointer), scale, photo).clamped(view, photo))
        };

        let pointer = ui.input(|i| i.pointer.interact_pos());
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        if self.held.is_some() && self.held_in != pane {
            // the other part moves the view
        } else if let Some(origin) = self.held {
            if !down || !ui.input(|i| i.focused) {
                self.held = None;
                self.zoom = None;
            } else if let (Some(zoom), Some(pointer)) = (&mut self.zoom, pointer) {
                let speed = glide::speed(pointer - origin);
                if speed != Vec2::ZERO {
                    let time = ui.input(|i| i.stable_dt).min(0.05);
                    zoom.center += speed * time * points / (photo * zoom.scale);
                    ui.ctx().request_repaint();
                }
            }
        } else if pressed && response.contains_pointer() && self.zoom.is_none() {
            // beside the photo there is nothing to magnify
            if let Some(pointer) = pointer.filter(|at| fitted.contains(*at) && !self.covered.is_some_and(|c| c.contains(*at))) {
                self.zoom = zoomed(None, pointer, magnify);
                (self.held, self.held_in) = (Some(pointer), pane);
            }
        } else if response.dragged_by(PointerButton::Primary)
            && let Some(zoom) = &mut self.zoom
        {
            zoom.center -= response.drag_delta() * points / (photo * zoom.scale);
        }
        if self.held.is_none()
            && let Some(pointer) = response.hover_pos()
        {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = (scroll * 0.002).exp() * pinch;
            if factor != 1.0 {
                let now = self.zoom.map_or(fit_scale, |z| z.scale);
                self.zoom = zoomed(self.zoom, pointer, (now * factor).min(MAX_SCALE.max(fit_scale)));
            }
        }
        let on_photo = response.hover_pos().is_some_and(|at| fitted.contains(at));
        response.on_hover_cursor(match (self.held, self.zoom) {
            (Some(_), _) => CursorIcon::AllScroll,
            (None, None) if !on_photo => CursorIcon::Default,
            (None, None) => CursorIcon::ZoomIn,
            (None, Some(_)) if down => CursorIcon::Grabbing,
            (None, Some(_)) => CursorIcon::Grab,
        });
    }

    /// Switches magnifying on or off. `pointer` is where the mouse is.
    pub fn toggle(&mut self, magnify: f32, target: Target, pointer: Option<Pos2>) {
        self.held = None;
        self.zoom = match self.zoom {
            None => Some(magnified(magnify, target, pointer, self.view)),
            Some(_) => None,
        };
    }
}

/// The view with the target magnified. Edges and corners are moved into sight
/// when the photo is drawn.
fn magnified(scale: f32, target: Target, pointer: Option<Pos2>, view: Option<View>) -> Zoom {
    match (target, pointer, view) {
        (Target::Spot(column, row), ..) => Zoom { scale, center: vec2(column as f32, row as f32) / 2.0 },
        (Target::Pointer, Some(at), Some(view)) if view.fitted.contains(at) => {
            let spot = (at - view.fitted.min) / view.fitted.size();
            Zoom::around(spot, (at - view.frame.center()) * view.pixels_per_point, scale, view.photo)
        }
        _ => Zoom { scale, center: Vec2::splat(0.5) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Vec2 = vec2(8000.0, 5000.0);
    const SCREEN: Vec2 = vec2(1000.0, 500.0);

    /// The part of the photo at `offset` screen pixels from the middle.
    fn spot_at(zoom: Zoom, offset: Vec2) -> Vec2 {
        zoom.center + offset / (PHOTO * zoom.scale)
    }

    #[test]
    fn zooming_keeps_the_spot_under_the_pointer() {
        let (spot, offset) = (vec2(0.3, 0.6), vec2(200.0, -100.0));
        for scale in [0.5, 1.0, 4.0] {
            let zoom = Zoom::around(spot, offset, scale, PHOTO).clamped(SCREEN, PHOTO);
            assert!((spot_at(zoom, offset) - spot).length() < 1e-5, "{zoom:?}");
        }
    }

    #[test]
    fn the_view_stays_on_the_photo() {
        let corner = Zoom::around(Vec2::ZERO, vec2(300.0, 200.0), 1.0, PHOTO).clamped(SCREEN, PHOTO);
        assert!((spot_at(corner, -SCREEN / 2.0) - Vec2::ZERO).length() < 1e-5);
        // smaller than the view: centered
        let small = Zoom { scale: 0.05, center: vec2(0.9, 0.1) }.clamped(SCREEN, PHOTO);
        assert_eq!(small.center, vec2(0.5, 0.5));
    }

    #[test]
    fn gliding_is_faster_further_away_up_to_a_limit() {
        assert_eq!(glide::speed(vec2(16.0, 16.0)), Vec2::ZERO);
        let (near, far) = (glide::speed(vec2(40.0, 0.0)), glide::speed(vec2(100.0, 0.0)));
        assert!(near.x > 0.0 && far.x > 3.0 * near.x);
        assert!((glide::speed(vec2(-900.0, 0.0)).x + 3600.0).abs() < 0.1);
    }

    #[test]
    fn magnifying_goes_where_it_is_set_to() {
        let frame = Rect::from_min_size(Pos2::new(100.0, 50.0), SCREEN);
        let fitted = Rect::from_center_size(frame.center(), vec2(800.0, 500.0));
        let view = Some(View { frame, fitted, photo: PHOTO, pixels_per_point: 1.0 });
        let to = |target, at| magnified(1.0, target, at, view).clamped(SCREEN, PHOTO);

        let mouse = fitted.min + vec2(200.0, 400.0);
        let zoom = to(Target::Pointer, Some(mouse));
        assert!((spot_at(zoom, mouse - frame.center()) - vec2(0.25, 0.8)).length() < 1e-5);
        for nowhere in [None, Some(Pos2::ZERO)] {
            assert_eq!(to(Target::Pointer, nowhere).center, vec2(0.5, 0.5));
        }
        assert_eq!(to(Target::Spot(1, 1), Some(mouse)).center, vec2(0.5, 0.5));
        let corner = to(Target::Spot(2, 0), Some(mouse));
        assert!((spot_at(corner, vec2(SCREEN.x, -SCREEN.y) / 2.0) - vec2(1.0, 0.0)).length() < 1e-5);
    }
}
