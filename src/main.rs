// no console window beside the app on Windows
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cards;
mod changelog;
mod color;
mod convert;
mod copied;
mod copier;
mod copies;
mod cull;
mod data_line;
mod develop;
mod dialogs;
mod exif;
mod export_panel;
mod exports;
mod facts;
mod file_page;
mod files;
mod filter;
mod formats;
mod going;
mod grid;
mod group;
mod hash;
mod history;
mod home;
mod icons;
mod jobs;
mod keys;
mod loader;
mod log;
mod marks;
mod metadata;
mod more;
mod name_editor;
mod name_field;
mod names;
mod opened;
mod operations;
mod page;
mod panel;
mod photo;
mod picture;
mod places;
mod popups;
mod preferences;
mod progress;
mod raw;
mod rename;
mod resize;
mod send;
mod sensor;
mod settings;
mod shelves;
mod slow;
mod system;
mod tasks;
mod theme;
mod timeline;
mod trees;
mod viewer;
mod write;
mod xmp;

fn main() -> eframe::Result<()> {
    log::start();
    log::write(&format!("NIPP {} {} on {}", changelog::VERSION, changelog::STAGE, std::env::consts::OS));
    let settings = settings::Settings::load();
    let size = settings.window.unwrap_or([1400.0, 860.0]);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NIPP")
            .with_icon(icon)
            .with_inner_size([size[0].max(900.0), size[1].max(600.0)])
            .with_min_inner_size([900.0, 600.0])
            .with_maximized(settings.maximized)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let result =
        eframe::run_native("NIPP", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, settings)))));
    if let Err(e) = &result {
        log::write(&format!("ERROR the window could not be opened: {e}"));
    }
    result
}
