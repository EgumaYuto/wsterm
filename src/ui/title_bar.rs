//! The title bar, shared by the main and settings windows.

use eframe::egui::{self, Color32, FontId, RichText, Sense, Ui, vec2};

use crate::style::Colors;
use crate::ui::theme::text_on;

/// Paints the title bar, because macOS leaves it unpainted in windows of a transparent app.
/// The window needs a full-size content view. `font` is the family of the title. `right` adds controls at the right end.
pub fn title_bar(ui: &mut Ui, title: &str, font: &str, fill: Color32, text: Color32, right: impl FnOnce(&mut Ui)) {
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
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        let controls = egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))).layout(layout);
        let controls = ui.scope_builder(controls, right).response.rect;
        // Leave the same room on both sides for the window buttons and `right`, to keep the title centered.
        // It changes only for a font so wide that the controls need more.
        let room = (rect.right() - controls.left() + 10.0).max(160.0);
        let font = FontId::new(13.0, egui::FontFamily::Name(font.into()));
        let title = RichText::new(title).font(font).color(text);
        ui.put(rect.shrink2(vec2(room, 0.0)), egui::Label::new(title).truncate().selectable(false));
    });
}

/// What `update_button` shows.
pub enum UpdateButton {
    /// Only text, while there is nothing to click.
    Status(String),
    Button {
        label: String,
        hint: String,
        /// Looks like a notification, because a new version is ready.
        ready: bool,
    },
}

/// Returns whether it was clicked.
pub fn update_button(ui: &mut Ui, button: UpdateButton, colors: &Colors) -> bool {
    let (label, hint, ready) = match button {
        UpdateButton::Status(status) => {
            ui.label(RichText::new(status).size(11.5).color(colors.muted));
            return false;
        }
        UpdateButton::Button { label, hint, ready } => (label, hint, ready),
    };
    ui.spacing_mut().button_padding = vec2(9.0, 0.0);
    ui.spacing_mut().interact_size.y = 18.0;
    let (text, fill) = match ready {
        true => (text_on(colors.accent), colors.accent),
        false => (colors.accent, colors.accent.gamma_multiply(0.15)),
    };
    let button = egui::Button::new(RichText::new(label).size(11.5).color(text)).fill(fill).corner_radius(9.0);
    let response = ui.add(button).on_hover_text(hint);
    if ready {
        // A dot with a gap around it to stand out from the button.
        let center = response.rect.right_top() + vec2(-2.0, 2.0);
        ui.painter().circle_filled(center, 5.0, colors.sidebar);
        ui.painter().circle_filled(center, 3.5, colors.ansi[1]);
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::fonts::{BOLD, install_fonts, use_configured_font};
    use eframe::egui::{Pos2, Rect, Shape};

    #[test]
    fn a_long_title_stays_centered_beside_the_update_button() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0));
        let colors = Colors::default();
        let title = "title ".repeat(100);
        // The last label needs more room than any real one, like a very wide font.
        let labels = ["Update to 99.99.99", "99.99.99 に更新", "Update to 99.99.99 and restart"];
        for family in ["Menlo", "Courier New", "Arial"] {
            let ctx = egui::Context::default();
            install_fonts(&ctx, family).unwrap();
            use_configured_font(&ctx);
            for label in labels {
                let mut button_rect = Rect::NOTHING;
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    title_bar(ui, &title, BOLD, colors.sidebar, colors.muted, |ui| {
                        let button = UpdateButton::Button { label: label.into(), hint: String::new(), ready: true };
                        update_button(ui, button, &colors);
                        button_rect = ui.min_rect();
                    });
                });
                output.textures_delta.clear();
                let title_rect = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                    Shape::Text(text) if text.galley.text() == title => Some(text.visual_bounding_rect()),
                    _ => None,
                });
                let (title_rect, what) = (title_rect.unwrap(), format!("{label} in {family}"));
                assert!((title_rect.center().x - screen.center().x).abs() < 5.0, "{what}: {title_rect:?}");
                assert!(button_rect.width() > 50.0 && screen.contains_rect(button_rect), "{what}: {button_rect:?}");
                assert!(title_rect.right() < button_rect.left(), "{what}: {title_rect:?} {button_rect:?}");
            }
        }
    }
}
