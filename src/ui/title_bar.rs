//! The title bar, shared by the main and settings windows.

use eframe::egui::{self, Color32, FontId, Sense, Ui, vec2};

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
        let title = egui::RichText::new(title).font(font).color(text);
        ui.put(rect.shrink2(vec2(160.0, 0.0)), egui::Label::new(title).truncate().selectable(false));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))).layout(layout), right);
    });
}
