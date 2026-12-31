mod app;
mod command;
mod i18n;
mod input;
mod link;
mod model;
mod process;
mod session;
mod settings;
mod state;
mod style;
mod terminal;
mod themes;
mod ui;
mod update;
mod view;

use eframe::egui;

fn main() -> eframe::Result {
    // SAFETY: no threads exist yet, so changing the environment is safe.
    unsafe {
        // Keep a child Claude Code from thinking it is nested when cabostty is started from Claude Code.
        std::env::remove_var("CLAUDECODE");
        // LANG is unset when launched from Finder, which garbles Japanese text.
        if std::env::var_os("LANG").is_none() {
            std::env::set_var("LANG", "ja_JP.UTF-8");
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        && let Err(e) = state::import_from_wsterm(home.as_ref())
    {
        eprintln!("could not import the wsterm settings: {e}");
    }
    // Without this, eframe puts its own icon in the Dock, even over the one in the app bundle.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("valid icon");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_icon(icon)
            .with_transparent(true)
            // macOS leaves the title bar of a transparent window unpainted, so `App` paints it.
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    eframe::run_native("cabostty", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
