//! How Export and UV/IR Convert write their files: where to, the format with
//! its settings, color space, size and photo data.

use egui::{Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use crate::app::App;
use crate::color::{SPACES, Space};
use crate::develop::Recipe;
use crate::facts;
use crate::formats::{self, Detail, FIRST_FOR_SHARING, FORMATS, Format, Has, LOSSLESS, Look, Sharpen, Speed};
use crate::going::Going;
use crate::icons::Icon;
use crate::raw;
use crate::tasks::Op;
use crate::theme::{self, Btn, Entry, FIELD, Label, bold, caption, palette, regular};

/// Room for the names of the settings.
const NAME: f32 = 104.0;

/// What the camera's embedded JPEGs are good for with the settings as they are.
#[derive(Default)]
struct Camera {
    /// Why they can't be used.
    off: String,
    /// Whether they are used.
    is_used: bool,
    /// How many of them are copied as they are.
    copied: usize,
    space: Option<Space>,
}

impl App {
    /// All raws need a large enough JPEG, so that no photo differs silently.
    fn camera(&self, op: Op, look: &Look) -> Camera {
        if op != Op::Export {
            return Camera::default();
        }
        let sent = self.file_page.sent.iter().map(|i| &self.cull.photos[*i]);
        let raws: Vec<_> = sent.filter(|p| p.is_raw()).collect();
        let long = |m: &crate::exif::Meta| m.width.max(m.height);
        let fits = |m: &crate::exif::Meta| m.picture_of(look.long_edge(long(m))).is_some();
        let small: Vec<_> = raws.iter().filter(|p| !fits(&p.meta)).collect();
        let least = small.iter().map(|p| p.meta.largest_picture().map_or(0, |e| e.width)).min();
        let off = match least {
            _ if raws.is_empty() => "Only for RAW photos.".to_owned(),
            None => String::new(),
            Some(0) => format!("{} no embedded JPEG.", if raws.len() == 1 { "This photo has" } else { "Some of these photos have" }),
            Some(px) if raws.len() == 1 => format!("The one in this photo is only {px} px wide. Resize to that or less to use it."),
            Some(px) => format!(
                "Too small in {} of {} RAW photos, the smallest is {px} px wide. Resize to that or less to use it.",
                small.len(),
                raws.len()
            ),
        };
        let is_used = look.embedded && off.is_empty();
        let is_copied = |m: &crate::exif::Meta| look.format == Format::Jpeg && look.long_edge(long(m)) == long(m);
        let copied = if is_used { raws.iter().filter(|p| is_copied(&p.meta)).count() } else { 0 };
        let space = raws.first().map(|p| crate::develop::camera_space(&p.meta));
        Camera { off, is_used, copied, space }
    }

    pub fn look(&mut self, op: Op) -> Look {
        self.plan(op).look.unwrap_or_default()
    }

    /// Whether the new files are made from the JPEGs inside the raws.
    pub fn uses_camera(&self, op: Op) -> bool {
        self.recipe(op).is_some_and(|r| r.look.embedded)
    }

    /// About how many bytes the new file of a photo will have.
    /// `camera` is `uses_camera`, which looks at all photos.
    pub fn guess(&self, op: Op, photo: usize, camera: bool) -> u64 {
        let out = &self.settings.more.out;
        let look = if op == Op::Convert { out.converting.look } else { out.export.look };
        let m = &self.cull.photos[photo].meta;
        let long = m.width.max(m.height);
        if camera
            && let Some(look) = look
            && self.cull.photos[photo].is_raw()
            && look.format == Format::Jpeg
            && look.long_edge(long) == long
            && let Some(inside) = m.largest_picture()
        {
            return inside.len;
        }
        (look.unwrap_or_default().guess_mb(m.width.max(1), m.height.max(1)) * 1e6) as u64
    }

    pub fn recipe(&self, op: Op) -> Option<Recipe> {
        let out = &self.settings.more.out;
        match op {
            Op::Export => {
                let look = out.export.look?;
                Some(Recipe { look: Look { embedded: self.camera(op, &look).is_used, ..look }, colors: None })
            }
            // a preset of Export can bring the switch along
            Op::Convert => Some(Recipe { look: Look { embedded: false, ..out.converting.look? }, colors: Some(out.colors) }),
            _ => None,
        }
    }

    /// The size of the largest photo of the page, in megapixels.
    fn megapixels(&self) -> f32 {
        let size = |i: &usize| {
            let m = &self.cull.photos[*i].meta;
            m.width as f32 * m.height as f32 / 1e6
        };
        self.file_page.sent.iter().map(size).fold(0.0, f32::max)
    }

    pub fn suggested_at_once(&self) -> usize {
        raw::suggested_at_once(self.megapixels())
    }

    /// How many photos to work on at once.
    pub fn at_once(&self, op: Op) -> usize {
        match op {
            Op::Convert if self.settings.more.out.at_once > 0 => self.settings.more.out.at_once,
            Op::Export | Op::Convert => self.suggested_at_once(),
            _ => 1,
        }
    }

    fn what_photos_have(&self, camera: &Camera) -> Vec<Has> {
        let has = |i: &usize| {
            let photo = &self.cull.photos[*i];
            if photo.is_raw() && camera.is_used {
                let long_edge = photo.meta.width.max(photo.meta.height);
                return Has { bits: 8, is_raw: false, long_edge, colors: crate::develop::camera_space(&photo.meta).width() };
            }
            Has {
                bits: if photo.is_raw() { 14 } else { photo.meta.bits.unwrap_or(8) as u8 },
                is_raw: photo.is_raw(),
                long_edge: photo.meta.width.max(photo.meta.height),
                colors: match photo.meta.color_space {
                    Some(2) => Space::AdobeRgb.width(),
                    Some(0xffff) if photo.form.is_finished() => Space::ProPhoto.width(),
                    _ if photo.is_raw() => Space::ProPhoto.width(),
                    _ => Space::Srgb.width(),
                },
            }
        };
        self.file_page.sent.iter().map(has).collect()
    }

    /// All settings below the presets.
    pub fn export_rows(&mut self, ui: &mut Ui, op: Op, going: &Going) {
        ui.add_space(2.0);
        theme::separator(ui);
        ui.add_space(2.0);

        theme::title(ui, "To");
        let beside = self.plan(op).beside;
        let choices = [
            (true, Label::Text("Same folder"), "Beside each photo"),
            (false, Label::Text("Custom folder"), "All into one folder"),
        ];
        if let Some(beside) = theme::wide_segment(ui, "where to", beside, &choices, &[]) {
            self.plan(op).beside = beside;
        }
        if !self.plan(op).beside {
            let plan = self.plan(op);
            if plan.to.is_empty() {
                plan.to.push(String::new());
            }
            let mut browse = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let size = vec2(ui.available_width() - 94.0, FIELD);
                let field = theme::text_field(ui, &mut plan.to[0], "Choose a folder", size);
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Output folder"));
                browse = Btn::new("Browse...").height(FIELD).width(87.0).show(ui).clicked();
            });
            if browse {
                self.pick_place(ui.ctx(), op, 0);
            }
        }
        ui.add_space(2.0);
        self.path_box(ui, op, going);
        ui.add_space(4.0);
        theme::strong_separator(ui);
        ui.add_space(4.0);

        let mut look = self.look(op);
        let camera = self.camera(op, &look);
        let has = self.what_photos_have(&camera);
        let tips = formats::tips(&look, &has);
        self.format_rows(ui, op, &mut look, &tips, &camera);
        self.size_line(ui, op);
        ui.add_space(4.0);
        theme::strong_separator(ui);
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - 110.0);
                theme::small_switch(ui, &mut look.resize, "Resize long edge");
            });
            ui.with_layout(theme::row_layout_right(), |ui| {
                ui.label(RichText::new("px").font(regular(13.0)).weak());
                ui.add_enabled_ui(look.resize, |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        theme::number(ui, &mut look.edge, 16..=20_000, 72.0);
                    })
                    .response
                    .on_hover_text("Smaller photos keep their size")
                });
            });
        });
        tip(ui, tips.size.as_deref());
        if look.resize {
            let about = "A smaller picture looks a little softer. This brings the detail back.";
            let all = [Sharpen::Off, Sharpen::Low, Sharpen::Medium, Sharpen::High];
            let choices = all.map(|s| (s, Label::Text(s.name()), ""));
            row(ui, "Sharpen", about, |ui| {
                if let Some(sharpen) = theme::wide_segment(ui, "sharpen", look.sharpen, &choices, &[]) {
                    look.sharpen = sharpen;
                }
            });
        }
        let keep = theme::small_switch(ui, &mut look.keep_data, "Keep photo data and marks");
        _ = keep;
        self.plan(op).look = Some(look);
    }

    fn format_rows(&mut self, ui: &mut Ui, op: Op, look: &mut Look, tips: &formats::Tips, camera: &Camera) {
        theme::title(ui, "Format");
        let entry = |(i, format): (usize, Format)| Entry {
            value: format,
            name: format.name(),
            note: format.use_for(),
            head: match i {
                0 => "Editing and print",
                FIRST_FOR_SHARING => "Sharing and web",
                _ => "",
            },
            off: "",
        };
        let entries: Vec<_> = FORMATS.into_iter().enumerate().map(entry).collect();
        let size = vec2(ui.available_width(), FIELD);
        if let Some(format) = theme::list_choice(ui, "Format", look.format, &entries, size, false) {
            look.format = format;
        }
        caption(ui, look.format.use_for());
        if op == Op::Export {
            let mut on = camera.is_used;
            let is_free = camera.off.is_empty();
            let switch = ui.add_enabled_ui(is_free, |ui| theme::small_switch(ui, &mut on, "Use Embedded JPEG"));
            if switch.inner {
                look.embedded = on;
            }
            if !is_free {
                let id = ui.scope_id().with("why not the embedded JPEG");
                ui.interact(switch.response.rect, id, Sense::hover()).on_hover_text(&camera.off);
            }
            let n = self.file_page.sent.len();
            if camera.copied > 0 && camera.copied == n {
                caption(ui, "Copied as it is, without compressing it again. So quality, size limit and color space don't apply.");
            } else if camera.copied > 0 {
                caption(ui, &format!("Copied as it is for {} of {n} photos. The settings below are for the others.", camera.copied));
            } else if camera.is_used {
                caption(ui, "Starts from the camera's own picture, not from the RAW data.");
            }
        }
        let is_copy = camera.copied > 0 && camera.copied == self.file_page.sent.len();

        let t = &mut look.tuning;
        let mut note = "";
        match look.format {
            Format::Tiff | Format::Psd | Format::Png => {}
            Format::Jpeg => _ = ui.add_enabled_ui(!is_copy, |ui| {
                let limit = t.jpeg_limit;
                let about = if limit { "The maximum file size decides the quality" } else { "" };
                ui.add_enabled_ui(!limit, |ui| quality(ui, "Quality", about, &mut t.jpeg_quality, 1..=100));
                ui.horizontal(|ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 110.0);
                        theme::small_switch(ui, &mut t.jpeg_limit, "Maximum file size");
                    });
                    ui.with_layout(theme::row_layout_right(), |ui| {
                        ui.label(RichText::new("MB").font(regular(13.0)).weak());
                        ui.add_enabled_ui(t.jpeg_limit, |ui| theme::number(ui, &mut t.jpeg_mb, 0.1..=200.0, 64.0));
                    });
                });
                if t.jpeg_limit {
                    caption(ui, "NIPP picks the best quality that fits, for each photo.");
                }
                let all = [(Detail::Full, "4:4:4"), (Detail::Half, "4:2:2"), (Detail::Quarter, "4:2:0")];
                let about = "4:4:4 keeps all color detail. 4:2:0 makes smaller files, and can soften thin lines between \
                             strong colors.";
                let choices = all.map(|(v, name)| (v, Label::Text(name), about));
                row(ui, "Color detail", about, |ui| {
                    if let Some(new) = theme::wide_segment(ui, "Color detail", t.jpeg_detail, &choices, &[]) {
                        t.jpeg_detail = new;
                    }
                });
            }),
            Format::WebP => {
                quality(ui, "Quality", "The end of the slider is lossless", &mut t.webp_quality, 1..=LOSSLESS);
                tip(ui, tips.quality.as_deref());
                if t.webp_quality >= LOSSLESS {
                    let all = [(Speed::Fast, "Fast"), (Speed::Medium, "Medium"), (Speed::Smallest, "Smallest")];
                    choice(ui, "Speed", &mut t.webp_speed, &all);
                }
                note = "At most 16,383 pixels a side. Capture One doesn't list this format.";
            }
        }
        if look.format.is_for_editing() {
            let mut deep = look.is_deep();
            choice(ui, "Bit depth", &mut deep, &[(false, "8-bit"), (true, "16-bit")]);
            look.set_deep(deep);
            tip(ui, tips.bits.as_deref());
        }
        let t = &mut look.tuning;
        if look.format == Format::Tiff {
            choice(ui, "Compression", &mut t.tiff_zip, &[(true, "ZIP"), (false, "None")]);
        }
        if look.format == Format::Png {
            quality(ui, "Compression", "", &mut t.png_level, 1..=9);
            note = "More compression only takes longer, the picture stays the same.";
        }
        if !note.is_empty() {
            caption(ui, note);
        }

        let is_deep = look.is_deep();
        let entry = |space: Space| Entry {
            value: space,
            name: space.name(),
            note: space.about(),
            head: "",
            off: if space == Space::ProPhoto && !is_deep { "Only at 16-bit" } else { "" },
        };
        let entries = SPACES.map(entry);
        let space = if is_copy { camera.space.unwrap_or(Space::Srgb) } else { look.used_space() };
        ui.add_enabled_ui(!is_copy, |ui| {
            row(ui, "Color space", "", |ui| {
                let size = vec2(ui.available_width(), FIELD);
                if let Some(space) = theme::list_choice(ui, "Color space", space, &entries, size, true) {
                    look.space = space;
                }
            });
        });
        if is_copy {
            return;
        }
        tip(ui, tips.space.as_deref());
    }

    /// The average size of a photo now, and about what it will be.
    fn size_line(&mut self, ui: &mut Ui, op: Op) {
        let sent = &self.file_page.sent;
        if sent.is_empty() {
            return;
        }
        let p = palette(ui.ctx());
        let n = sent.len() as u64;
        let now = sent.iter().map(|i| self.cull.photos[*i].main_bytes).sum::<u64>() / n;
        let camera = self.uses_camera(op);
        let then = sent.iter().map(|i| self.guess(op, *i, camera)).sum::<u64>() / n;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let y = rect.center().y;
        let now = theme::layout_text(ui, facts::size(now), regular(14.0));
        let then = theme::layout_text(ui, facts::size(then), bold(14.0));
        let arrow = pos2(rect.left() + now.size().x + 17.0, y);
        let after = pos2(arrow.x + 17.0, y - then.size().y / 2.0);
        ui.painter().galley(pos2(rect.left(), y - now.size().y / 2.0), now, p.muted);
        Icon::Arrow.paint(ui.painter(), Rect::from_center_size(arrow, Vec2::splat(15.0)), p.muted);
        ui.painter().galley(after, then, p.text);
        response.on_hover_text("Average size of a photo now, and about what it will be");
    }

    /// The settings for UV/IR Convert in a window. Returns whether to close it.
    pub fn export_dialog(&mut self, ui: &mut Ui) -> bool {
        let op = Op::Convert;
        let screen = ui.ctx().content_rect();
        let size = vec2((screen.width() - 90.0).min(1500.0), screen.height() - 90.0);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let head = area.with_max_y(area.top() + 34.0);
        let n = self.file_page.sent.len();
        let is_changed = self.file_page.window.clone().is_some_and(|before| before != *self.plan(op));
        let mut close = false;
        theme::area(ui, head, theme::row_layout_right(), |ui| {
            close = theme::icon_button(ui, Icon::Cross, "Close (Esc)").clicked();
            if is_changed && Btn::new("Undo changes").height(30.0).show(ui).clicked()
                && let Some(before) = self.file_page.window.clone()
            {
                *self.plan(op) = before;
            }
            ui.with_layout(theme::row_layout(), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new("Export settings").font(theme::heavy(21.0)));
                ui.label(RichText::new(format!("for {} in UV/IR Convert", facts::count(n, "photo"))).weak());
            });
        });
        let body = area.with_min_y(head.bottom() + 12.0);
        let left = body.with_max_x(body.left() + (body.width() * 0.4).min(384.0));
        let right = body.with_min_x(left.right() + 22.0);
        close | self.going_in_window(ui, left, right, op)
    }
}

/// A setting with its name at the left.
fn row(ui: &mut Ui, name: &str, about: &str, content: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, response) = ui.allocate_exact_size(vec2(NAME, FIELD), Sense::hover());
        let p = palette(ui.ctx());
        let color = if ui.is_enabled() { p.text } else { p.text.gamma_multiply(0.45) };
        let text = theme::fit_text(ui.painter(), name, regular(14.0), color, NAME);
        ui.painter().galley(rect.left_center() - vec2(0.0, text.size().y / 2.0), text, color);
        if !about.is_empty() {
            response.on_hover_text(about);
        }
        content(ui);
    });
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, name: &str, value: &mut T, all: &[(T, &'static str)]) {
    let choices: Vec<_> = all.iter().map(|(v, name)| (*v, Label::Text(name), "")).collect();
    row(ui, name, "", |ui| {
        if let Some(new) = theme::wide_segment(ui, name, *value, &choices, &[]) {
            *value = new;
        }
    });
}

/// A slider and a number. Past 100 it says "Lossless".
fn quality(ui: &mut Ui, name: &str, about: &str, value: &mut u8, range: std::ops::RangeInclusive<u8>) {
    row(ui, name, about, |ui| {
        let (low, high) = (*range.start(), *range.end());
        let mut at = *value as f32;
        let width = ui.available_width() - 72.0;
        let slider = theme::thumb_slider(ui, &mut at, low as f32..=high as f32, 1.0, width, about);
        if slider.changed() {
            *value = at as u8;
        }
        if *value >= LOSSLESS {
            ui.label(RichText::new("Lossless").font(bold(13.0)));
        } else {
            theme::number(ui, value, low..=high.min(100), 64.0);
        }
    });
}

/// A note in yellow, that never stops anything.
fn tip(ui: &mut Ui, text: Option<&str>) {
    let Some(text) = text else { return };
    let width = ui.available_width();
    let text = ui.painter().layout(text.to_owned(), regular(12.5), theme::LAMP, width - 22.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, text.size().y), Sense::hover());
    Icon::Tip.paint(ui.painter(), Rect::from_min_size(rect.min + vec2(0.0, 1.0), Vec2::splat(15.0)), theme::LAMP);
    ui.painter().galley(rect.min + vec2(22.0, 0.0), text, theme::LAMP);
}
