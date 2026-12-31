//! The title bar, shared by the main and settings windows.

use eframe::egui::{self, Color32, FontId, RichText, Sense, Ui, vec2};

use crate::style::Colors;
use crate::terminal::fonts::UI_BOLD;

/// Paints the title bar, because macOS leaves it unpainted in windows of a transparent app.
/// The window needs a full-size content view. `right` adds controls at the right end.
pub fn title_bar(ui: &mut Ui, title: &str, fill: Color32, text: Color32, right: impl FnOnce(&mut Ui)) {
    /// Height of the macOS title bar.
    const HEIGHT: f32 = 28.0;
    if ui.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let frame = egui::Frame::new().fill(fill);
    egui::Panel::top("title_bar").exact_size(HEIGHT).frame(frame).show_separator_line(false).show(ui, |ui| {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.double_clicked() {
            let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if response.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        // Leave the same room on both sides for the window buttons and `right`, to keep the title centered.
        let font = FontId::new(13.0, egui::FontFamily::Name(UI_BOLD.into()));
        let title = RichText::new(title).font(font).color(text);
        ui.put(rect.shrink2(vec2(160.0, 0.0)), egui::Label::new(title).truncate().selectable(false));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))).layout(layout), right);
    });
}

/// What `update_button` shows.
pub enum UpdateButton {
    /// Only text, while there is nothing to click.
    Status(String),
    Button {
        label: &'static str,
        hint: String,
        /// Adds a notification dot.
        dot: bool,
    },
}

/// Returns whether it was clicked.
pub fn update_button(ui: &mut Ui, button: UpdateButton, colors: &Colors) -> bool {
    let (label, hint, dot) = match button {
        UpdateButton::Status(status) => {
            ui.label(RichText::new(status).size(11.5).color(colors.muted));
            return false;
        }
        UpdateButton::Button { label, hint, dot } => (label, hint, dot),
    };
    ui.spacing_mut().button_padding = vec2(9.0, 0.0);
    ui.spacing_mut().interact_size.y = 18.0;
    let button = egui::Button::new(RichText::new(label).size(11.5).color(colors.accent))
        .fill(colors.accent.gamma_multiply(0.15))
        .corner_radius(9.0);
    let response = ui.add(button).on_hover_text(hint);
    if dot {
        // With a gap around it to stand out from the button.
        let center = response.rect.right_top() + vec2(-2.0, 2.0);
        ui.painter().circle_filled(center, 5.0, colors.sidebar);
        ui.painter().circle_filled(center, 3.5, colors.ansi[1]);
    }
    response.clicked()
}
