//! The look shared with Nvertd's games and weather app: colors, the Red Hat
//! Display typeface, and the controls egui doesn't have in that style.

use std::ops::RangeInclusive;
use std::sync::Arc;

use egui::{
    Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Galley, Layout, Margin,
    Painter, Pos2, Rect, Response, RichText, Role, Sense, Shadow, Stroke, StrokeKind, TextStyle, Theme, Ui, UiBuilder,
    Vec2, Visuals, WidgetInfo, pos2, vec2,
};

use crate::icons::Icon;

/// Space between sections.
pub const GAP: f32 = 12.0;
/// Height of buttons, fields and segment controls.
pub const CONTROL: f32 = 36.0;
const RADIUS: u8 = 10;
/// Height of input boxes and lists to choose from.
pub const FIELD: f32 = 32.0;
const SWITCH: Vec2 = vec2(28.0, 16.0);
const TRANSITION: f32 = 0.15;

pub struct Palette {
    pub background: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub accent: Color32,
    pub pick: Color32,
    pub error: Color32,
    pub keep: Color32,
    pub reject: Color32,
    /// Behind photos.
    pub stage: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const DARK: Palette = Palette {
    background: rgb(0x36393f),
    surface: rgb(0x2f3136),
    raised: rgb(0x40444b),
    text: rgb(0xf0f1f2),
    muted: rgb(0xb9bbbe),
    line: rgb(0x4f545c),
    primary: rgb(0xe3e5e8),
    on_primary: rgb(0x202225),
    accent: rgb(0x8ea1ff),
    pick: rgb(0xfbc02d),
    error: rgb(0xff9a8c),
    keep: rgb(0x40c86e),
    reject: rgb(0xeb504b),
    stage: rgb(0x26282c),
};

const LIGHT: Palette = Palette {
    background: rgb(0xe9edf3),
    surface: rgb(0xffffff),
    raised: rgb(0xf1f4f9),
    text: rgb(0x232b42),
    muted: rgb(0x5a647c),
    line: rgb(0xcbd2de),
    primary: rgb(0x232b42),
    on_primary: rgb(0xffffff),
    accent: rgb(0x2f59d9),
    pick: rgb(0xe8a300),
    error: rgb(0xa52f10),
    keep: rgb(0x1f9d50),
    reject: rgb(0xd5393f),
    stage: rgb(0xdde3ec),
};

const DANGER: Color32 = rgb(0xc93036);
/// On yellow and orange.
pub const DARK_TEXT: Color32 = rgb(0x202225);
/// Shows that a filter is on.
pub const LAMP: Color32 = rgb(0xff9a3c);

pub fn palette(ctx: &egui::Context) -> &'static Palette {
    palette_of(ctx.theme())
}

fn palette_of(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
    }
}

pub fn set_light(ctx: &egui::Context, light: bool) {
    ctx.set_theme(if light { Theme::Light } else { Theme::Dark });
}

/// Sets up the fonts and both color themes.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    for theme in [Theme::Dark, Theme::Light] {
        ctx.set_visuals_of(theme, visuals(theme));
    }
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, heavy(22.0)),
            (TextStyle::Body, regular(14.0)),
            (TextStyle::Button, bold(14.0)),
            (TextStyle::Small, regular(12.5)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.interact_size = vec2(CONTROL, CONTROL);
        style.spacing.button_padding = vec2(14.0, 8.0);
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.handle_min_length = 36.0;
        style.interaction.tooltip_delay = 0.4;
        style.interaction.selectable_labels = false;
        style.url_in_tooltip = false;
    });
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heavy".into()))
}

/// Red Hat Display in three weights, each followed by egui's own fonts for
/// the characters it lacks, such as arrows.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let weights: [(FontFamily, &str, &'static [u8]); 3] = [
        (FontFamily::Proportional, "red-hat-500", include_bytes!("../assets/RedHatDisplay-500.ttf")),
        (bold(1.0).family, "red-hat-700", include_bytes!("../assets/RedHatDisplay-700.ttf")),
        (heavy(1.0).family, "red-hat-800", include_bytes!("../assets/RedHatDisplay-800.ttf")),
    ];
    // Red Hat Display has no arrows, so a font of three signs brings them.
    let arrows = FontData::from_static(include_bytes!("../assets/arrows.ttf"));
    fonts.font_data.insert("arrows".to_owned(), Arc::new(arrows));
    for (family, name, data) in weights {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(data)));
        let mut chain = vec![name.to_owned(), "arrows".to_owned()];
        chain.extend(fallback.iter().cloned());
        fonts.families.insert(family, chain);
    }
    fonts
}

fn visuals(theme: Theme) -> Visuals {
    let p = palette_of(theme);
    let mut v = theme.default_visuals();
    let line = Stroke::new(1.0, p.line);

    v.panel_fill = p.background;
    v.window_fill = p.surface;
    v.window_stroke = line;
    v.window_corner_radius = CornerRadius::same(18);
    v.menu_corner_radius = CornerRadius::same(14);
    v.popup_shadow = Shadow { offset: [0, 8], blur: 26, spread: 0, color: Color32::from_black_alpha(0x60) };
    v.window_shadow = v.popup_shadow;
    v.text_edit_bg_color = Some(p.background);
    v.extreme_bg_color = p.background;
    v.faint_bg_color = p.raised;
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.line;
    v.selection.stroke = Stroke::new(1.5, p.accent);

    let states = [
        (&mut v.widgets.noninteractive, p.surface, p.text),
        (&mut v.widgets.inactive, p.surface, p.text),
        (&mut v.widgets.hovered, p.raised, p.text),
        (&mut v.widgets.active, p.line, p.text),
        (&mut v.widgets.open, p.raised, p.text),
    ];
    for (state, fill, text) in states {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = line;
        state.fg_stroke = Stroke::new(1.0, text);
        state.corner_radius = CornerRadius::same(RADIUS);
        state.expansion = 0.0;
    }
    v
}

/// Draws a section at `rect` and shows its content inside.
pub fn section<R>(ui: &mut Ui, rect: Rect, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.painter().rect_filled(rect, 14, palette(ui.ctx()).surface);
    let inner = Rect::from_min_max(rect.min + vec2(10.0, 9.0), rect.max - vec2(10.0, 10.0));
    area(ui, inner, Layout::top_down(Align::Min), content)
}

/// Shows content within `rect`, clipped to it, without moving the cursor.
pub fn area<R>(ui: &mut Ui, rect: Rect, layout: Layout, content: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    // focus rings and shadows may stick out a little
    child.shrink_clip_rect(rect.expand(4.0));
    content(&mut child)
}

/// The same over the whole width, in the next line of this height.
pub fn area_here<R>(ui: &mut Ui, height: f32, layout: Layout, content: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    area(ui, rect, layout, content)
}

pub fn row_layout() -> Layout {
    Layout::left_to_right(Align::Center)
}

pub fn row_layout_right() -> Layout {
    Layout::right_to_left(Align::Center)
}

/// A smaller, quieter line of text.
pub fn caption(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).small().weak())
}

pub fn title(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).font(bold(14.0)))
}

pub fn layout_text(ui: &Ui, text: impl Into<String>, font: FontId) -> Arc<Galley> {
    ui.painter().layout_no_wrap(text.into(), font, Color32::PLACEHOLDER)
}

/// Text on one line, ending in "..." where it doesn't fit.
pub fn fit_text(painter: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// What a button looks like.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    /// Switched on.
    On,
    Primary,
    Danger,
    /// Filled with this color, for marks that are set.
    Set(Color32, Color32),
}

/// A button with an icon, a text or both.
pub struct Btn<'a> {
    icon: Option<Icon>,
    end_icon: Option<Icon>,
    icon_color: Option<Color32>,
    text: &'a str,
    look: Look,
    height: f32,
    padding: f32,
    width: Option<f32>,
    corners: CornerRadius,
    font: f32,
    icon_size: f32,
    muted: bool,
    tip: &'a str,
}

impl<'a> Btn<'a> {
    pub fn new(text: &'a str) -> Self {
        Btn {
            icon: None,
            end_icon: None,
            icon_color: None,
            text,
            look: Look::Plain,
            height: CONTROL,
            padding: 14.0,
            width: None,
            corners: CornerRadius::same(RADIUS),
            font: 14.0,
            icon_size: 20.0,
            muted: false,
            tip: "",
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A small one after the text.
    pub fn end_icon(mut self, icon: Icon) -> Self {
        self.end_icon = Some(icon);
        self
    }

    pub fn icon_color(mut self, color: Color32) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = size;
        self
    }

    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    pub fn on(self, on: bool) -> Self {
        if on { self.look(Look::On) } else { self }
    }

    pub fn small(mut self) -> Self {
        (self.height, self.padding, self.font) = (28.0, 10.0, 12.5);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }

    /// The left part of a button in two parts.
    pub fn first(mut self) -> Self {
        self.corners = CornerRadius { ne: 0, se: 0, ..self.corners };
        self
    }

    /// The right part.
    pub fn second(mut self) -> Self {
        self.corners = CornerRadius { nw: 0, sw: 0, ..self.corners };
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let p = palette(ui.ctx());
        let text = layout_text(ui, self.text, bold(self.font));
        let gap = if self.icon.is_some() && !self.text.is_empty() { 7.0 } else { 0.0 };
        let icon = if self.icon.is_some() { self.icon_size } else { 0.0 };
        let end = if self.end_icon.is_some() { 20.0 } else { 0.0 };
        let content = icon + gap + end + if self.text.is_empty() { 0.0 } else { text.size().x };
        let size = vec2(self.width.unwrap_or(content + 2.0 * self.padding), self.height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());

        let enabled = ui.is_enabled();
        let hovered = enabled && response.hovered();
        let (fill, color, line) = match self.look {
            Look::Plain if hovered => (p.raised, p.text, p.line),
            Look::Plain => (p.surface, if self.muted { p.muted } else { p.text }, p.line),
            Look::On => (if hovered { p.raised } else { p.line }, p.text, p.line),
            Look::Primary => {
                let fill = if hovered { p.primary.lerp_to_gamma(p.background, 0.14) } else { p.primary };
                (fill, p.on_primary, fill)
            }
            Look::Danger => {
                let fill = if hovered { DANGER.lerp_to_gamma(Color32::BLACK, 0.12) } else { DANGER };
                (fill, Color32::WHITE, fill)
            }
            Look::Set(fill, text) => (fill, text, fill),
        };
        let fade = if enabled { 1.0 } else { 0.42 };
        // text made for a full fill can't be read on a faded one
        let color = if enabled || !matches!(self.look, Look::Primary | Look::Danger) {
            color.gamma_multiply(fade)
        } else {
            p.text.gamma_multiply(0.6)
        };
        let stroke = Stroke::new(1.0, line.gamma_multiply(fade));
        ui.painter().rect(rect, self.corners, fill.gamma_multiply(fade), stroke, StrokeKind::Inside);
        let mut x = rect.center().x - content / 2.0;
        if let Some(which) = self.icon {
            let at = Rect::from_center_size(pos2(x + icon / 2.0, rect.center().y), Vec2::splat(icon));
            let tint = if matches!(self.look, Look::Set(..)) { None } else { self.icon_color };
            which.paint(ui.painter(), at, tint.map_or(color, |c| c.gamma_multiply(fade)));
            x += icon + gap;
        }
        if let Some(which) = self.end_icon {
            let at = pos2(x + text.size().x + 14.0, rect.center().y);
            which.paint_lines(ui.painter(), Rect::from_center_size(at, Vec2::splat(13.0)), color, 2.6);
        }
        ui.painter().galley(pos2(x, rect.center().y - text.size().y / 2.0), text, color);
        focus_ring(ui, &response, rect, RADIUS);

        let name = if self.text.is_empty() { self.tip } else { self.text };
        let on = self.look == Look::On || matches!(self.look, Look::Set(..));
        response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, name));
        with_tip(response, self.tip)
    }
}

fn with_tip(response: Response, tip: &str) -> Response {
    if tip.is_empty() { response } else { response.on_hover_text(tip).on_disabled_hover_text(tip) }
}

/// Shows two buttons as the parts of one.
pub fn split<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let height = CONTROL;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = -1.0; // they share a line
        ui.allocate_ui_with_layout(vec2(0.0, height), Layout::left_to_right(Align::Center), content).inner
    })
    .inner
}

/// A square button with only an icon. `tip` names it on hover.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    icon_button_with(ui, icon, tip, CONTROL, false, false)
}

pub fn icon_button_with(ui: &mut Ui, icon: Icon, tip: &str, size: f32, on: bool, mirrored: bool) -> Response {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    let hovered = response.hovered() && enabled;
    if on || hovered {
        ui.painter().rect_filled(rect, RADIUS, if on { p.line } else { p.raised });
    }
    let color = if on || hovered { p.text } else { p.muted };
    let at = Rect::from_center_size(rect.center(), Vec2::splat(20.0_f32.min(size * 0.62)));
    let color = color.gamma_multiply(if enabled { 1.0 } else { 0.4 });
    if mirrored {
        icon.paint_mirrored(ui.painter(), at, color);
    } else {
        icon.paint(ui.painter(), at, color);
    }
    focus_ring(ui, &response, rect, RADIUS);
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, tip));
    with_tip(response, tip)
}

/// A one-line text field.
pub fn text_field(ui: &mut Ui, text: &mut String, hint: &str, size: Vec2) -> Response {
    let font = if size.y < 30.0 { 12.5 } else { 14.0 };
    let right = if size.y < 30.0 { 6 } else { 11 };
    field(ui, text, hint, size, (11, right), regular(font))
}

/// A field with room for something else at both ends.
pub fn wide_field(ui: &mut Ui, text: &mut String, hint: &str, size: Vec2, left: i8, right: i8) -> Response {
    field(ui, text, hint, size, (left, right), regular(14.0))
}

/// A text field with an icon at its left.
pub fn icon_field(ui: &mut Ui, icon: Icon, text: &mut String, hint: &str, size: Vec2) -> Response {
    let small = size.y < 30.0;
    let (left, icon_size) = if small { (24, 13.0) } else { (32, 16.0) };
    let right = if small { 6 } else { 11 };
    let response = field(ui, text, hint, size, (left, right), regular(if small { 12.5 } else { 14.0 }));
    let at = pos2(response.rect.left() + left as f32 / 2.0 + 1.5, response.rect.center().y);
    let color = palette(ui.ctx()).muted;
    icon.paint(ui.painter(), Rect::from_center_size(at, Vec2::splat(icon_size)), color);
    response
}

/// The small cross at the right end of a field.
pub fn clear_button(ui: &mut Ui, field: Rect, tip: &str) -> bool {
    let rect = Rect::from_center_size(pos2(field.right() - 19.0, field.center().y), Vec2::splat(28.0));
    area(ui, rect, row_layout(), |ui| {
        icon_button_with(ui, Icon::Cross, tip, 28.0, false, false).on_hover_cursor(egui::CursorIcon::Default).clicked()
    })
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, size: Vec2, (left, right): (i8, i8), font: FontId) -> Response {
    ui.scope(|ui| {
        let radius = CornerRadius::same(if size.y < 30.0 { 7 } else { 9 });
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.corner_radius = radius;
        }
        ui.spacing_mut().interact_size.y = size.y;
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .font(font)
                .margin(Margin { left, right, top: 0, bottom: 0 })
                .align(Align2::LEFT_CENTER)
                .min_size(size)
                .desired_width(size.x - left as f32 - right as f32),
        )
    })
    .inner
}

/// A choice from a list that opens on click. Returns the new pick.
pub fn dropdown<T: Copy + PartialEq>(ui: &mut Ui, id: &str, value: T, choices: &[(T, &str)], size: Vec2) -> Option<T> {
    dropdown_or(ui, id, Some(value), "", choices, size)
}

/// The same, showing `hint` while nothing is picked.
pub fn dropdown_or<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: Option<T>,
    hint: &str,
    choices: &[(T, &str)],
    size: Vec2,
) -> Option<T> {
    let name = choices.iter().find(|(v, _)| Some(*v) == value).map_or(hint, |(_, name)| *name);
    let mut picked = None;
    ui.scope(|ui| {
        let p = palette(ui.ctx());
        ui.spacing_mut().interact_size.y = size.y;
        ui.spacing_mut().button_padding = vec2(9.0, 4.0);
        ui.style_mut().text_styles.insert(TextStyle::Button, regular(13.0));
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = p.background;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.corner_radius = CornerRadius::same(9);
        }
        egui::ComboBox::from_id_salt(id)
            .selected_text(name)
            .width(size.x)
            .truncate()
            .height(420.0)
            .icon(|ui, rect, visuals, _| {
                let at = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
                Icon::Down.paint(ui.painter(), at, visuals.fg_stroke.color);
            })
            .show_ui(ui, |ui| {
                ui.spacing_mut().interact_size.y = 27.0;
                ui.spacing_mut().item_spacing.y = 1.0;
                for (choice, name) in choices {
                    if ui.selectable_label(Some(*choice) == value, *name).clicked() && Some(*choice) != value {
                        picked = Some(*choice);
                    }
                }
            });
    });
    picked
}

/// A line of a list that explains itself.
pub struct Entry<T> {
    pub value: T,
    pub name: &'static str,
    pub note: &'static str,
    /// Stands above it, for the first of a kind.
    pub head: &'static str,
    /// Why it can't be picked, if it can't.
    pub off: &'static str,
}

/// A choice from a list with an explanation of each. With `below` it stands
/// under the name, else at the right.
pub fn list_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: T,
    entries: &[Entry<T>],
    size: Vec2,
    below: bool,
) -> Option<T> {
    let p = palette(ui.ctx());
    let name = entries.iter().find(|e| e.value == value).map_or("", |e| e.name);
    let (rect, button) = ui.allocate_exact_size(size, Sense::click());
    let fill = if button.hovered() { p.raised } else { p.background };
    ui.painter().rect(rect, 9, fill, Stroke::new(1.0, p.line), StrokeKind::Inside);
    let text = fit_text(ui.painter(), name, regular(13.0), p.text, size.x - 40.0);
    ui.painter().galley(rect.left_center() + vec2(10.0, -text.size().y / 2.0), text, p.text);
    let arrow = Rect::from_center_size(rect.right_center() - vec2(17.0, 0.0), Vec2::splat(13.0));
    Icon::Down.paint(ui.painter(), arrow, p.muted);
    focus_ring(ui, &button, rect, 9);
    button.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, id));
    let mut picked = None;
    egui::Popup::menu(&button).gap(4.0).width(size.x.max(300.0)).frame(popup_frame(ui.ctx(), 6)).show(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for entry in entries {
            if !entry.head.is_empty() {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                let at = rect.left_center() + vec2(9.0, 1.0);
                ui.painter().text(at, Align2::LEFT_CENTER, entry.head, bold(12.0), p.muted);
            }
            let is_off = !entry.off.is_empty();
            let height = if below { 42.0 } else { 29.0 };
            let sense = if is_off { Sense::hover() } else { Sense::click() };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
            let is_now = entry.value == value;
            if is_now || (response.hovered() && !is_off) {
                ui.painter().rect_filled(rect, 7, if is_now { p.line } else { p.raised });
            }
            let fade = if is_off { 0.45 } else { 1.0 };
            let y = if below { rect.top() + 13.0 } else { rect.center().y };
            let color = p.text.gamma_multiply(fade);
            ui.painter().text(pos2(rect.left() + 9.0, y), Align2::LEFT_CENTER, entry.name, bold(13.0), color);
            let note = if is_off { entry.off } else { entry.note };
            let (at, align) = match below {
                true => (pos2(rect.left() + 9.0, rect.top() + 30.0), Align2::LEFT_CENTER),
                false => (pos2(rect.right() - 9.0, y), Align2::RIGHT_CENTER),
            };
            ui.painter().text(at, align, note, regular(12.5), p.muted.gamma_multiply(fade));
            focus_ring(ui, &response, rect, 7);
            response.widget_info(|| WidgetInfo::selected(Role::MenuItem, !is_off, is_now, entry.name));
            if response.clicked() {
                picked = (!is_now).then_some(entry.value);
                ui.close();
            }
        }
    });
    picked
}

/// Choices in a row, one of them picked. Each is a value, its name or icon,
/// and an explanation shown on hover. Fills `width` if given. Returns the new pick.
pub fn segment<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: T,
    choices: &[(T, Label, &str)],
    width: Option<f32>,
) -> Option<T> {
    segment_with(ui, id, value, choices, width, false, &[])
}

/// The same with the picked one in yellow, over the whole width. Those in
/// `off` can't be picked.
pub fn wide_segment<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: T,
    choices: &[(T, Label, &str)],
    off: &[T],
) -> Option<T> {
    let width = ui.available_width();
    segment_with(ui, id, value, choices, Some(width), true, off)
}

fn segment_with<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: T,
    choices: &[(T, Label, &str)],
    width: Option<f32>,
    is_yellow: bool,
    off: &[T],
) -> Option<T> {
    const PADDING: f32 = 4.0;
    let p = palette(ui.ctx());
    let names: Vec<Option<Arc<Galley>>> = choices
        .iter()
        .map(|(_, label, _)| match label {
            Label::Text(name) => Some(layout_text(ui, *name, bold(14.0))),
            Label::Icon(_) => None,
        })
        .collect();
    let widths: Vec<f32> = names.iter().map(|n| n.as_ref().map_or(20.0, |n| n.size().x)).collect();
    let all: f32 = widths.iter().sum();
    let count = choices.len() as f32;
    let width = width.unwrap_or(all + count * 25.0 + 2.0 * PADDING);
    let (track, _) = ui.allocate_exact_size(vec2(width, if is_yellow { FIELD } else { CONTROL }), Sense::hover());
    let padding = if is_yellow { 3.0 } else { PADDING };
    let inner = track.shrink(padding);
    // equal parts look better where there is room
    let is_even = is_yellow && widths.iter().all(|w| *w < inner.width() / count);
    let spare = (inner.width() - all) / count;
    let mut left = inner.left();
    let parts: Vec<Rect> = widths
        .iter()
        .map(|w| {
            let part = Rect::from_min_size(pos2(left, inner.top()), vec2(if is_even { inner.width() / count } else { w + spare }, inner.height()));
            left = part.right();
            part
        })
        .collect();

    let id = ui.scope_id().with(id);
    let responses: Vec<Response> =
        parts.iter().enumerate().map(|(i, part)| ui.interact(*part, id.with(i), Sense::click())).collect();
    let picked =
        responses.iter().zip(choices).find(|(r, (choice, ..))| r.clicked() && *choice != value && !off.contains(choice)).map(|(_, c)| c.0);

    let enabled = ui.is_enabled();
    let fade = if enabled { 1.0 } else { 0.42 };
    ui.painter().rect_filled(track, RADIUS, p.background);
    let now = choices.iter().position(|(choice, ..)| *choice == value);
    if let Some(now) = now {
        // measured from the track's left so that it doesn't trail behind
        // when the window is resized
        let slide = |name: &str, to: f32| {
            track.left() + ui.ctx().animate_value_with_time(id.with(name), to - track.left(), TRANSITION)
        };
        let (left, right) = (slide("left", parts[now].left()), slide("right", parts[now].right()));
        let pill = Rect::from_x_y_ranges(left..=right, inner.y_range());
        let fill = if is_yellow { p.pick } else { p.line };
        ui.painter().rect_filled(pill, 7, fill.gamma_multiply(fade));
    }
    for (i, (response, name)) in responses.into_iter().zip(names).enumerate() {
        let (_, label, tip) = &choices[i];
        let selected = now == Some(i);
        let color = match () {
            _ if off.contains(&choices[i].0) => p.muted.gamma_multiply(0.5),
            _ if selected && is_yellow => DARK_TEXT,
            _ if selected || (response.hovered() && enabled) => p.text,
            _ => p.muted,
        }
        .gamma_multiply(fade);
        let center = parts[i].center();
        let title = match (label, name) {
            (Label::Icon(icon), _) => {
                icon.paint(ui.painter(), Rect::from_center_size(center, Vec2::splat(20.0)), color);
                *tip
            }
            (Label::Text(text), name) => {
                if let Some(name) = name {
                    ui.painter().galley(center - name.size() / 2.0, name, color);
                }
                *text
            }
        };
        focus_ring(ui, &response, parts[i], 7);
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, selected, title));
        with_tip(response, tip);
    }
    picked
}

#[derive(Clone, Copy)]
pub enum Label {
    Text(&'static str),
    Icon(Icon),
}

/// A list in the app's own look that opens on a button. Each entry has a
/// text, and whether it is the picked one. Returns the one clicked.
pub fn menu(button: &Response, head: &str, entries: &[(String, bool)]) -> Option<usize> {
    menu_with(button, head, entries, &[])
}

/// The same, with a reason for each entry that can't be used as it is.
pub fn menu_with(button: &Response, head: &str, entries: &[(String, bool)], bad: &[String]) -> Option<usize> {
    let mut picked = None;
    egui::Popup::menu(button).gap(4.0).frame(popup_frame(&button.ctx, 5).corner_radius(10)).show(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.spacing_mut().interact_size.y = 26.0;
        if !head.is_empty() {
            ui.label(RichText::new(head).font(regular(12.0)).weak());
        }
        for (i, (text, is_on)) in entries.iter().enumerate() {
            let why = bad.get(i).map_or("", String::as_str);
            let mut text = RichText::new(text).font(regular(13.0));
            if !why.is_empty() {
                text = text.color(palette(ui.ctx()).error);
            }
            let entry = ui.add(egui::Button::selectable(*is_on, text).min_size(vec2(130.0, 26.0)));
            if entry.clicked() {
                picked = Some(i);
            }
            if !why.is_empty() {
                entry.on_hover_text(why);
            }
        }
    });
    picked
}

/// An on/off switch followed by its label. Clicking either flips it.
/// Returns whether it was flipped.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    switch_with(ui, on, label, CONTROL).0
}

/// The same in a lower line, for lists.
pub fn small_switch(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    switch_with(ui, on, label, 28.0).0
}

/// The lowest, several of which fit beside each other. Also returns the
/// response, to explain it.
pub fn tiny_switch(ui: &mut Ui, on: &mut bool, label: &str) -> (bool, Response) {
    switch_with(ui, on, label, 20.0)
}

fn switch_with(ui: &mut Ui, on: &mut bool, label: &str, height: f32) -> (bool, Response) {
    let is_tiny = height < 28.0;
    let p = palette(ui.ctx());
    let pill_size = SWITCH;
    let gap = if label.is_empty() {
        0.0
    } else if is_tiny {
        7.0
    } else {
        9.0
    };
    let wrap = if is_tiny { f32::INFINITY } else { (ui.available_width() - pill_size.x - gap).max(60.0) };
    let font = regular(if is_tiny { 13.0 } else { 14.0 });
    let text = ui.painter().layout(label.to_owned(), font, Color32::PLACEHOLDER, wrap);
    let size = vec2(pill_size.x + gap + text.size().x, height.max(text.size().y));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let flipped = response.clicked();
    if flipped {
        *on = !*on;
    }

    let fade = if ui.is_enabled() { 1.0 } else { 0.45 };
    let t = ui.ctx().animate_bool_with_time(response.id, *on, TRANSITION);
    let pill = Rect::from_center_size(rect.left_center() + vec2(pill_size.x / 2.0, 0.0), pill_size);
    let fill = p.line.lerp_to_gamma(p.pick, t).gamma_multiply(fade);
    ui.painter().rect_filled(pill, pill_size.y / 2.0, fill);
    let half = pill_size.y / 2.0;
    let knob = pos2(egui::lerp(pill.left() + half..=pill.right() - half, t), pill.center().y);
    let color = Color32::WHITE.lerp_to_gamma(DARK_TEXT, t);
    ui.painter().circle_filled(knob, 6.0, color.gamma_multiply(fade));
    let at = pos2(pill.right() + gap, rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, p.text.gamma_multiply(fade));
    focus_ring(ui, &response, pill, 8);

    let (enabled, on) = (ui.is_enabled(), *on);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, on, label));
    (flipped, response)
}

/// A slider of the given width, for the size of thumbnails.
pub fn thumb_slider(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: f32,
    width: f32,
    tip: &str,
) -> Response {
    const KNOB: f32 = 7.0;
    let p = palette(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
    let (low, high) = (*range.start(), *range.end());
    let old = *value;
    if let Some(at) = response.interact_pointer_pos() {
        let part = ((at.x - rect.left() - KNOB) / (width - 2.0 * KNOB)).clamp(0.0, 1.0);
        *value = low + ((high - low) * part / step).round() * step;
    }
    if response.has_focus() {
        ui.memory_mut(|m| {
            let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            m.set_focus_lock_filter(response.id, filter);
        });
        let steps =
            ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        *value += steps * step;
    }
    *value = value.clamp(low, high);
    if *value != old {
        response.mark_changed();
    }
    let fade = if ui.is_enabled() { 1.0 } else { 0.45 };
    let x = rect.left() + KNOB + (width - 2.0 * KNOB) * ((*value - low) / (high - low)).clamp(0.0, 1.0);
    let rail = Rect::from_center_size(rect.center(), vec2(width, 6.0));
    ui.painter().rect_filled(rail, 3, p.line.gamma_multiply(fade));
    ui.painter().rect_filled(rail.with_max_x(x), 3, p.pick.gamma_multiply(fade));
    ui.painter().circle_filled(pos2(x, rect.center().y), KNOB, p.pick.gamma_multiply(fade));
    focus_ring(ui, &response, rect, 8);
    let (enabled, now) = (ui.is_enabled(), *value as f64);
    response.widget_info(|| WidgetInfo::slider(enabled, now, tip));
    with_tip(response, tip)
}

/// A slider of the given width.
pub fn slider(ui: &mut Ui, value: &mut f32, range: RangeInclusive<f32>, step: f32, width: f32) -> Response {
    let p = palette(ui.ctx());
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 17.5; // the handle is this / 2.5
        ui.spacing_mut().slider_width = width;
        ui.spacing_mut().slider_rail_height = 5.0;
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = p.accent;
        visuals.handle_shape = egui::style::HandleShape::Circle;
        visuals.widgets.inactive.bg_fill = p.line; // the rail
        for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
            state.corner_radius = CornerRadius::same(3);
        }
        ui.add(egui::Slider::new(value, range).step_by(step as f64).show_value(false).trailing_fill(true))
    })
    .inner
}

/// A number to type or drag.
pub fn number<N: egui::emath::Numeric>(ui: &mut Ui, value: &mut N, range: RangeInclusive<N>, width: f32) -> bool {
    ui.scope(|ui| {
        let fill = palette(ui.ctx()).background;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = fill;
        ui.spacing_mut().interact_size = vec2(width, 32.0);
        ui.spacing_mut().button_padding.x = 4.0;
        ui.add(egui::DragValue::new(value).range(range).speed(0.05)).changed()
    })
    .inner
}

pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, palette(ui.ctx()).accent);
        ui.painter().rect_stroke(rect.expand(1.0), radius, stroke, StrokeKind::Outside);
    }
}

/// A line across, between parts.
pub fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, palette(ui.ctx()).line);
}

/// A line that divides more than `separator`.
pub fn strong_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.5), Sense::hover());
    let p = palette(ui.ctx());
    ui.painter().rect_filled(rect, 0, p.line.lerp_to_gamma(p.muted, 0.35));
}

/// A short upright line, between parts of a row.
pub fn upright_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, 22.0), Sense::hover());
    let line = Rect::from_center_size(rect.center(), vec2(1.0, 22.0));
    ui.painter().rect_filled(line, 0, palette(ui.ctx()).line);
}

/// A small message in the lower left corner of a picture.
pub fn floating_note(painter: &Painter, corner: Pos2, text: &str) {
    let p = palette(painter.ctx());
    let text = painter.layout_no_wrap(text.to_owned(), bold(13.0), p.text);
    let size = text.size() + vec2(24.0, 13.0);
    let rect = Rect::from_min_size(corner + vec2(10.0, -10.0 - size.y), size);
    painter.rect(rect, RADIUS, p.surface, Stroke::new(1.0, p.line), StrokeKind::Inside);
    painter.galley(rect.center() - text.size() / 2.0, text, p.text);
}

/// Height of a progress bar.
pub const PROGRESS: f32 = 6.0;

/// How far something is, from 0 to 1.
pub fn progress(ui: &mut Ui, fraction: f32) {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), PROGRESS), Sense::hover());
    ui.painter().rect_filled(rect, 3, p.line);
    let done = rect.with_max_x(rect.left() + rect.width() * fraction.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 3, p.accent);
}

/// A box to tick. `None` stands for some of several.
pub fn paint_tick(painter: &Painter, center: Pos2, on: Option<bool>) {
    let p = palette(painter.ctx());
    let rect = Rect::from_center_size(center, Vec2::splat(16.0));
    if on == Some(false) {
        painter.rect(rect, 4, p.surface, Stroke::new(1.5, p.muted), StrokeKind::Inside);
        return;
    }
    painter.rect_filled(rect, 4, p.pick);
    match on {
        Some(_) => Icon::Check.paint_lines(painter, rect.shrink(1.5), DARK_TEXT, 3.4),
        None => _ = painter.rect_filled(Rect::from_center_size(center, vec2(8.0, 2.0)), 0, DARK_TEXT),
    }
}

/// The frame of popups that open on buttons.
pub fn popup_frame(ctx: &egui::Context, margin: i8) -> Frame {
    let p = palette(ctx);
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(14)
        .inner_margin(Margin::same(margin))
        .shadow(Shadow { offset: [0, 8], blur: 26, spread: 0, color: Color32::from_black_alpha(0x60) })
}

/// The frame of dialogs.
pub fn dialog_frame(ctx: &egui::Context) -> Frame {
    popup_frame(ctx, 28).corner_radius(18)
}

/// Scroll bars that are always in sight, slim until the mouse is on them.
pub fn show_scroll_bars(ui: &mut Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_width = 4.0;
    (scroll.dormant_background_opacity, scroll.active_background_opacity) = (0.35, 0.35);
    (scroll.dormant_handle_opacity, scroll.active_handle_opacity) = (0.55, 0.7);
}
