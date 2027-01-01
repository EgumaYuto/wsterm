//! Messages above the panes.

use eframe::egui::{Sense, Ui};

use super::title_bar::{UpdateButton, update_button};
use crate::app::command::{Command, Target};
use crate::i18n::t;
use crate::model::Unresumed;
use crate::style::Colors;

/// Draws what the user should know now, if anything.
pub struct Notices<'a> {
    pub colors: &'a Colors,
    /// What a second try to close would close, although an agent is running.
    pub close_armed: Option<Target>,
    /// Set when a new version is ready to install.
    pub update: Option<UpdateButton>,
    /// Shows until the configuration is fixed.
    pub config_error: Option<&'a str>,
    /// Shows until the user clicks it.
    pub error: Option<&'a str>,
}

impl Notices<'_> {
    pub fn show(self, ui: &mut Ui) -> Vec<Command> {
        let mut commands = Vec::new();
        let closing = match self.close_armed {
            Some(Target::Pane(_)) => Some(t!("notice.close_running")),
            Some(Target::Tab(_)) => Some(t!("notice.close_tab")),
            Some(Target::Section(_)) | None => None,
        };
        if let Some(text) = closing {
            ui.colored_label(self.colors.accent, text);
        }
        // The button is in the title bar, which full screen hides.
        if let Some(button) = self.update
            && ui.input(|i| i.viewport().fullscreen.unwrap_or(false))
            && update_button(ui, button, self.colors)
        {
            commands.push(Command::Update);
        }
        if let Some(error) = self.config_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(error) = self.error
            && ui.colored_label(ui.visuals().error_fg_color, error).interact(Sense::click()).clicked()
        {
            commands.push(Command::DismissError);
        }
        commands
    }
}

/// Draws above one terminal that its session was not resumed. Returns whether the user clicked it.
pub fn unresumed(ui: &mut Ui, unresumed: &Unresumed) -> bool {
    let text = t!("notice.not_resumed", command = unresumed.command);
    ui.colored_label(ui.visuals().error_fg_color, text).interact(Sense::click()).clicked()
}
