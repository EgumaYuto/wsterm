//! The configuration: reads the file, applies it, and saves what the settings window changes.

use std::path::Path;

use eframe::egui;

use crate::i18n::{self, t};
use crate::style::{self, Style};
use crate::terminal::fonts;
use crate::ui::settings::{self, Settings};
use crate::ui::theme;

fn settings_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("settings")
}

pub struct Config {
    pub style: Style,
    /// Contents of the file when last read.
    text: Option<String>,
    /// Why the file or its font could not be used.
    pub error: Option<String>,
    /// False while the file cannot be read or has a mistake.
    pub valid: bool,
    pub settings: Option<Settings>,
    /// Changed in the settings but not saved yet.
    unsaved: bool,
}

impl Config {
    /// Applies the default style and then the file.
    pub fn new(ctx: &egui::Context, home: Option<&Path>) -> Self {
        let mut config =
            Self { style: Style::default(), text: None, error: None, valid: true, settings: None, unsaved: false };
        fonts::use_configured_font(ctx);
        config.apply(ctx, Style::default(), true);
        config.reload(ctx, home);
        config
    }

    /// Applies the configuration file if it changed. Keeps the current style if it has a mistake.
    pub fn reload(&mut self, ctx: &egui::Context, home: Option<&Path>) {
        if self.unsaved {
            return;
        }
        let text = match style::read(home) {
            Ok(text) => text,
            Err(e) => {
                self.error = Some(t!("error.config_read", error = e));
                self.text = None;
                self.valid = false;
                return;
            }
        };
        if self.text.as_ref() == Some(&text) {
            return;
        }
        let parsed = style::parse(&text);
        self.valid = parsed.is_ok();
        match parsed {
            Ok(style) => {
                let font_changed = style.font.family != self.style.font.family || self.error.is_some();
                self.apply(ctx, style, font_changed);
            }
            Err(e) => self.error = Some(t!("error.config_invalid", error = e)),
        }
        self.text = Some(text);
    }

    /// Keeps the current error unless it loads the fonts, because only that shows whether the font exists.
    fn apply(&mut self, ctx: &egui::Context, style: Style, load_fonts: bool) {
        i18n::set(style.general.language);
        if load_fonts {
            self.error = fonts::install_fonts(ctx, &style.font.family).err();
        }
        let (theme, visuals) = theme::visuals(&style.colors);
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, visuals);
        self.style = style;
        ctx.request_repaint();
    }

    pub fn open_settings(&mut self, ctx: &egui::Context) {
        if self.settings.is_some() {
            ctx.send_viewport_cmd_to(settings_id(), egui::ViewportCommand::Focus);
        } else {
            self.settings = Some(Settings::new());
        }
    }

    /// Shows the settings if they are open. Applies changes at once and saves them. Returns an error to show.
    /// `denied` tells that macOS shows no notifications from cabostty.
    pub fn settings_window(&mut self, ctx: &egui::Context, home: Option<&Path>, denied: bool) -> Result<(), String> {
        let Some(settings) = &mut self.settings else { return Ok(()) };
        let mut style = self.style.clone();
        let window = egui::ViewportBuilder::default()
            .with_title(t!("settings.window"))
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_inner_size(settings::SIZE)
            .with_min_inner_size(settings::SIZE)
            .with_minimize_button(false)
            .with_maximize_button(false);
        let response = fonts::with_settings_font(ctx, || {
            ctx.show_viewport_immediate(settings_id(), window, |ui, _| {
                settings.show(ui, &mut style, self.valid, denied)
            })
        });
        if response.changed {
            let font_changed = style.font.family != self.style.font.family;
            self.apply(ctx, style, font_changed);
            self.unsaved = true;
        }
        if response.close {
            self.settings = None;
        }
        let mut result = Ok(());
        // Save once a slider or color is released, not on every step of the drag.
        if self.unsaved && (!response.dragging || response.close) {
            result = self.save(home);
        }
        if response.open_file
            && let Err(e) = style::open_in_editor(home)
        {
            result = Err(t!("error.config_open", error = e));
        }
        result
    }

    /// Saves changes that were not saved yet, because the user quits during a drag.
    pub fn save_on_exit(&mut self, home: Option<&Path>) -> Result<(), String> {
        if self.unsaved { self.save(home) } else { Ok(()) }
    }

    fn save(&mut self, home: Option<&Path>) -> Result<(), String> {
        self.unsaved = false;
        let text = style::write(home, &self.style).map_err(|e| t!("error.settings_save", error = e))?;
        self.text = Some(text);
        Ok(())
    }
}
