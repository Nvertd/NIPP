//! The settings window: its sections at the left, the chosen one at the right.

use egui::{Event, Rect, RichText, ScrollArea, Sense, Ui, Vec2, pos2, vec2};

use crate::app::App;
use crate::dialogs::{heading, key_cap, open_file};
use crate::icons::Icon;
use crate::keys::{self, Action, Combo, PARTS, Taps};
use crate::log;
use crate::theme::{self, Btn, Look, bold, caption, palette, regular};

#[derive(Clone, Copy, Default, PartialEq)]
enum Section {
    #[default]
    Viewing,
    Keyboard,
    Marks,
    Trouble,
}

const SECTIONS: [(Section, Icon, &str); 4] = [
    (Section::Viewing, Icon::Photo, "Viewing"),
    (Section::Keyboard, Icon::Keyboard, "Keyboard"),
    (Section::Marks, Icon::Star, "Saving marks"),
    (Section::Trouble, Icon::Warning, "Troubleshooting"),
];

#[derive(Default)]
pub struct Preferences {
    section: Section,
    /// The action that waits for its new key.
    waiting: Option<Waiting>,
    /// What the keys are searched for.
    search: String,
    /// Puts the cursor back into the search.
    to_search: bool,
}

struct Waiting {
    action: Action,
    state: State,
    taps: Taps,
}

enum State {
    ForKey,
    /// These keys belong to another action.
    Taken(Combo, Action),
    Refused,
}

const LIST: f32 = 168.0;
const HEIGHT: f32 = 470.0;
const ROW: f32 = 36.0;

impl App {
    pub fn settings_dialog(&mut self, ui: &mut Ui) {
        heading(ui, "Settings");
        let height = HEIGHT.min(ui.ctx().content_rect().height() - 230.0);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let p = palette(ui.ctx());
        let list = area.with_max_x(area.left() + LIST);
        theme::area(ui, list, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (section, icon, name) in SECTIONS {
                if section_button(ui, icon, name, self.preferences.section == section) {
                    self.preferences = Preferences { section, ..Preferences::default() };
                }
            }
        });
        let x = list.right() + 13.0;
        ui.painter().vline(x, area.y_range(), egui::Stroke::new(1.0, p.line));
        let content = area.with_min_x(x + 20.0);
        theme::area(ui, content, egui::Layout::top_down(egui::Align::Min), |ui| match self.preferences.section {
            Section::Viewing => self.viewing(ui),
            Section::Keyboard => self.keyboard(ui),
            Section::Marks => saving_marks(ui),
            Section::Trouble => troubleshooting(ui),
        });
    }

    fn viewing(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        theme::title(ui, "Grid");
        theme::switch(ui, &mut s.more.double_click, "Double-click to open a photo");
        caption(ui, "When off, open it with the view buttons or their key. A click always just selects.");
        ui.add_space(14.0);
        theme::title(ui, "Photo");
        theme::switch(ui, &mut s.arrows_change_group, "Previous and next photo go on to the next group");
        caption(ui, "When off, only the keys for the previous and next group change groups.");
    }

    fn keyboard(&mut self, ui: &mut Ui) {
        let search = &mut self.preferences.search;
        let size = vec2(ui.available_width(), theme::CONTROL);
        let field = theme::icon_field(ui, Icon::Find, search, "Search by action or key, such as magnify or Z", size);
        let is_cleared = !search.is_empty() && theme::clear_button(ui, field.rect, "Clear the search (Esc)");
        if is_cleared {
            search.clear();
        }
        if is_cleared || std::mem::take(&mut self.preferences.to_search) {
            field.request_focus();
        }
        if field.has_focus() {
            self.preferences.waiting = None; // the keys go into the field
        }
        ui.add_space(2.0);
        let (top, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let reset = top.with_min_x(top.right() - 88.0);
        let about = top.with_max_x(reset.left() - 16.0);
        theme::area(ui, about, egui::Layout::top_down(egui::Align::Min), |ui| {
            let text = "Click an action, then press its new key. Ctrl, Alt and Shift can be held with it, or be the \
                        key: press and release one alone.";
            caption(ui, if cfg!(target_os = "macos") { text.replace("Ctrl, Alt", "Cmd, Option") } else { text.to_owned() });
        });
        theme::area(ui, reset, theme::row_layout_right(), |ui| {
            ui.add_enabled_ui(self.settings.keys.is_any_changed(), |ui| {
                if Btn::new("Reset all").small().width(reset.width()).show(ui).clicked() {
                    self.settings.keys = Default::default();
                    self.preferences.waiting = None;
                }
            });
        });
        ui.add_space(2.0);
        ScrollArea::vertical().id_salt("keys").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut any = false;
            for (part, actions) in &PARTS {
                let fits = |a: &&Action| a.fits(&self.preferences.search, &self.settings.keys);
                let actions: Vec<Action> = actions.iter().filter(fits).copied().collect();
                if actions.is_empty() {
                    continue;
                }
                ui.add_space(if any { 12.0 } else { 0.0 });
                any = true;
                theme::title(ui, *part);
                for action in actions {
                    self.key_row(ui, action);
                }
            }
            if !any {
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    ui.label(RichText::new("No action has that name or key").weak());
                });
            }
        });
    }

    fn key_row(&mut self, ui: &mut Ui, action: Action) {
        let p = palette(ui.ctx());
        let waiting = self.preferences.waiting.as_ref().filter(|w| w.action == action);
        let row_width = ui.available_width() - 14.0; // beside the scroll bar
        let taken = waiting.is_some_and(|w| !matches!(w.state, State::ForKey));
        let (rect, response) =
            ui.allocate_exact_size(vec2(row_width, ROW * if taken { 2.0 } else { 1.0 }), Sense::click());
        if waiting.is_some() || response.hovered() {
            ui.painter().rect_filled(rect, 9, if waiting.is_some() { p.line } else { p.raised });
        }
        let first = rect.with_max_y(rect.top() + ROW);
        let mut x = first.left() + 11.0;
        if let Action::Color(tag) = action {
            let dot = Rect::from_center_size(pos2(x + 7.0, first.center().y), Vec2::splat(14.0));
            ui.painter().rect_filled(dot, 4, tag.color());
            x += 23.0;
        }
        let name = action.name();
        let text = theme::fit_text(ui.painter(), &name, regular(14.0), p.text, first.right() - x - 190.0);
        ui.painter().galley(pos2(x, first.center().y - text.size().y / 2.0), text, p.text);

        enum Do {
            Nothing,
            Wait,
            Stop,
            Set(Vec<Combo>),
            Reset,
        }
        let mut what = if response.clicked() { Do::Wait } else { Do::Nothing };
        let right = Rect::from_min_max(pos2(first.right() - 186.0, first.top()), first.max - vec2(6.0, 0.0));
        theme::area(ui, right, theme::row_layout_right(), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if waiting.is_some() {
                if theme::icon_button_with(ui, Icon::Cross, "Cancel (Esc)", 26.0, false, false).clicked() {
                    what = Do::Stop;
                }
                if !self.settings.keys.of(action).is_empty() && Btn::new("No key").small().show(ui).clicked() {
                    what = Do::Set(Vec::new());
                }
                if !taken {
                    ui.label(RichText::new("Press a key").color(p.pick).font(bold(13.0)));
                }
                return;
            }
            if self.settings.keys.is_changed(action) {
                if theme::icon_button_with(ui, Icon::Reset, "Back to the usual key", 26.0, false, false).clicked() {
                    what = Do::Reset;
                }
            } else {
                ui.add_space(26.0 + 6.0);
            }
            let combos = self.settings.keys.of(action);
            if combos.is_empty() {
                ui.label(RichText::new("None").weak().font(regular(13.0)));
            }
            for combo in combos.iter().rev() {
                key_cap(ui, &combo.label());
            }
        });

        if let Some(waiting) = waiting.filter(|_| taken) {
            let second = first.translate(vec2(0.0, ROW - 3.0)).shrink2(vec2(11.0, 0.0));
            theme::area(ui, second, theme::row_layout(), |ui| match waiting.state {
                State::Taken(combo, other) => {
                    let text = format!("{} is already used: {}", combo.label(), other.name());
                    let button = 86.0;
                    let text = theme::fit_text(ui.painter(), &text, bold(13.0), p.pick, ui.available_width() - 100.0);
                    ui.label(text);
                    ui.with_layout(theme::row_layout_right(), |ui| {
                        if Btn::new("Use it here").small().look(Look::Primary).width(button).show(ui).clicked() {
                            what = Do::Set(vec![combo]);
                        }
                    });
                }
                _ => _ = ui.label(RichText::new("That key can't be used. Press another.").color(p.pick)),
            });
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Key for: {name}")));
        theme::focus_ring(ui, &response, rect.shrink(1.0), 9);

        match what {
            Do::Nothing => return,
            Do::Wait => {
                self.preferences.waiting = Some(Waiting { action, state: State::ForKey, taps: Taps::default() });
                ui.memory_mut(|m| m.stop_text_input());
                return;
            }
            Do::Stop => {}
            Do::Set(combos) => self.settings.keys.set(action, &combos),
            Do::Reset => self.settings.keys.reset(action),
        }
        self.preferences.waiting = None;
    }

    /// Gives the next key to the action that waits for one, before anything
    /// else in the window reacts to it.
    pub fn take_new_key(&mut self, ctx: &egui::Context) {
        let Some(waiting) = &mut self.preferences.waiting else { return };
        let mut pressed = None;
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                pressed = pressed.or(waiting.taps.next(event).map(Combo::tapped));
                match event {
                    Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                        if !keys::is_held_with_others(*key) {
                            pressed = pressed.or(Some(Combo::pressed(*key, *modifiers)));
                        }
                    }
                    Event::Key { .. } | Event::Text(_) => {}
                    Event::Copy | Event::Cut | Event::Paste(_) => waiting.state = State::Refused,
                    _ => return true,
                }
                false
            });
        });
        let Some(combo) = pressed else { return };
        let action = waiting.action;
        if combo.key == egui::Key::Escape {
            self.preferences.waiting = None;
        } else if keys::is_reserved(combo.key) {
            waiting.state = State::Refused;
        } else if let Some(other) = self.settings.keys.taken_by(combo, action) {
            waiting.state = State::Taken(combo, other);
        } else {
            self.settings.keys.set(action, &[combo]);
            self.preferences.waiting = None;
        }
    }

    /// When the window closes. It opens again at the same section.
    pub fn close_preferences(&mut self) {
        self.preferences = Preferences { section: self.preferences.section, ..Preferences::default() };
    }

    /// Escape clears the search first, before it closes the window.
    pub fn leave_key_search(&mut self, ctx: &egui::Context) {
        let is_waiting = self.preferences.waiting.is_some();
        if !is_waiting
            && !self.preferences.search.is_empty()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.preferences.search.clear();
            self.preferences.to_search = true;
        }
    }
}

fn section_button(ui: &mut Ui, icon: Icon, name: &str, on: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    if on || response.hovered() {
        ui.painter().rect_filled(rect, 10, if on { p.line } else { p.raised });
    }
    let color = if on || response.hovered() { p.text } else { p.muted };
    let at = Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), Vec2::splat(18.0));
    icon.paint(ui.painter(), at, color);
    let at = rect.left_center() + vec2(38.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, name, bold(14.0), color);
    theme::focus_ring(ui, &response, rect, 10);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
    response.clicked()
}

fn saving_marks(ui: &mut Ui) {
    theme::title(ui, "Where marks are saved");
    caption(
        ui,
        "Keep, reject, stars, colors and keywords go into an .xmp file beside each RAW photo, and inside JPEGs. RAW \
         files are not changed.",
    );
    ui.add_space(14.0);
    theme::title(ui, "Capture One");
    caption(
        ui,
        "It reads .xmp files when its setting Image > Metadata > Auto Sync Sidecar XMP is on Load or Full Sync. It \
         has no keep or reject, so use stars or colors for it.",
    );
}

fn troubleshooting(ui: &mut Ui) {
    theme::title(ui, "Log file");
    caption(ui, format!("NIPP writes down what it does in {}", log::path().display()));
    ui.add_space(4.0);
    if Btn::new("Open log file").small().show(ui).clicked() {
        open_file(&log::path());
    }
}
