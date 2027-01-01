//! Settings window. It edits a `Style`; `App` applies and saves the result.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, KeyboardShortcut, Layout, Modifiers, RichText, Sense,
    Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::i18n::{Language, t};
use crate::style::{self, Colors, NewTabDirectory, Style};
use crate::terminal::fonts::SETTINGS_BOLD;
use crate::themes::{THEMES, Theme};
use crate::ui::title_bar::title_bar;

pub const SIZE: [f32; 2] = [400.0, 560.0];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Appearance,
    Colors,
    General,
}

pub struct Settings {
    /// Installed monospaced font families.
    families: BTreeSet<String>,
    page: Page,
}

#[derive(Default)]
pub struct Response {
    pub changed: bool,
    /// The mouse button is down, so a slider or color may still be changing.
    pub dragging: bool,
    pub open_file: bool,
    pub close: bool,
}

impl Settings {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let faces = db.faces().filter(|f| f.monospaced);
        // Names starting with a dot are private to macOS.
        let families = faces.filter_map(|f| f.families.first()).map(|(name, _)| name.clone());
        Self { families: families.filter(|n| !n.starts_with('.')).collect(), page: Page::Appearance }
    }

    /// Fills the settings window. The terminal stays visible in its own window as a live preview.
    /// `editable` is false while the file has a mistake, so that saving cannot damage it.
    /// `denied` tells that the user does not allow notifications from cabostty in the settings of macOS.
    pub fn show(&mut self, ui: &mut Ui, style: &mut Style, editable: bool, denied: bool) -> Response {
        let mut response = Response::default();
        let before = style.clone();
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let fill = ui.visuals().window_fill;
        title_bar(ui, t!("settings.title"), SETTINGS_BOLD, fill, style.colors.muted, |_| {});
        let frame = egui::Frame::new().fill(fill).inner_margin(16.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
            ui.spacing_mut().button_padding = vec2(10.0, 5.0);
            self.pages(ui);
            ui.add_space(4.0);

            egui::Panel::bottom("settings_footer").frame(egui::Frame::new()).show_separator_line(false).show(
                ui,
                |ui| {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(editable, egui::Button::new(t!("settings.reset"))).clicked() {
                            *style = Style::default();
                        }
                        response.open_file = ui.button(t!("settings.open_file")).clicked();
                    });
                },
            );
            if !editable {
                let text = t!("settings.broken");
                ui.colored_label(ui.visuals().error_fg_color, text);
            }
            egui::ScrollArea::vertical().id_salt(self.page as u8).auto_shrink(false).show(ui, |ui| {
                ui.add_enabled_ui(editable, |ui| match self.page {
                    Page::Appearance => self.appearance(ui, style),
                    Page::Colors => colors(ui, &mut style.colors),
                    Page::General => general(ui, style, denied),
                });
            });
        });
        response.changed = *style != before;
        response.dragging = ui.input(|i| i.pointer.any_down());
        let hit = |m, k| ui.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        response.close = ui.input(|i| i.viewport().close_requested())
            || hit(Modifiers::COMMAND, Key::Comma)
            || hit(Modifiers::COMMAND, Key::W)
            // Esc closes an open list of fonts or color picker first.
            || (!popup_open && hit(Modifiers::NONE, Key::Escape));
        response
    }

    fn pages(&mut self, ui: &mut Ui) {
        let pages = [
            (Page::Appearance, t!("settings.appearance")),
            (Page::Colors, t!("settings.colors")),
            (Page::General, t!("settings.general")),
        ];
        ui.columns(pages.len(), |columns| {
            for (ui, (page, label)) in columns.iter_mut().zip(pages) {
                let button = egui::Button::selectable(self.page == page, label).min_size(vec2(0.0, 28.0));
                if ui.vertical_centered_justified(|ui| ui.add(button)).inner.clicked() {
                    self.page = page;
                }
            }
        });
    }

    fn appearance(&self, ui: &mut Ui, style: &mut Style) {
        let font = &mut style.font;
        section(ui, t!("settings.text"));
        row(ui, t!("settings.font"), |ui| {
            egui::ComboBox::from_id_salt("family").width(190.0).selected_text(font.family.clone()).show_ui(ui, |ui| {
                for name in &self.families {
                    ui.selectable_value(&mut font.family, name.clone(), name);
                }
            });
        });
        slider(ui, t!("settings.size"), &mut font.size, style::FONT_SIZE, 0.5);
        slider(ui, t!("settings.line_height"), &mut font.line_height, style::LINE_HEIGHT, 0.05);

        section(ui, t!("settings.layout"));
        slider(ui, t!("settings.padding"), &mut style.layout.padding, style::PADDING, 1.0);
        slider(ui, t!("settings.sidebar_width"), &mut style.layout.sidebar_width, style::SIDEBAR_WIDTH, 10.0);

        section(ui, t!("settings.background"));
        transparency(ui, &mut style.colors.background_opacity);
    }
}

fn colors(ui: &mut Ui, colors: &mut Colors) {
    section(ui, t!("settings.theme"));
    let width = (ui.available_width() - 10.0) / 2.0;
    egui::Grid::new("themes").num_columns(2).spacing([10.0, 10.0]).show(ui, |ui| {
        for (i, theme) in THEMES.iter().enumerate() {
            if theme_card(ui, theme, theme.matches(colors), width) {
                theme.apply(colors);
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.add_space(4.0);
    egui::CollapsingHeader::new(t!("settings.customize")).show(ui, |ui| {
        for (label, value) in [
            (t!("settings.text"), &mut colors.foreground),
            (t!("settings.background"), &mut colors.background),
            (t!("settings.cursor"), &mut colors.cursor),
            (t!("settings.selection"), &mut colors.selection),
            (t!("settings.sidebar"), &mut colors.sidebar),
            (t!("settings.accent"), &mut colors.accent),
            (t!("settings.muted"), &mut colors.muted),
        ] {
            row(ui, label, |ui| color(ui, value));
        }
        ui.label(t!("settings.ansi"));
        for row in colors.ansi.chunks_mut(8) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.spacing_mut().interact_size.x = 28.0;
                row.iter_mut().for_each(|c| color(ui, c));
            });
        }
    });
}

fn general(ui: &mut Ui, style: &mut Style, denied: bool) {
    let note = |ui: &mut Ui, text: &str| {
        ui.add(egui::Label::new(RichText::new(text).color(style.colors.muted)).wrap());
    };
    let language = &mut style.general.language;
    row(ui, t!("settings.language"), |ui| {
        egui::ComboBox::from_id_salt("language").width(150.0).selected_text(language.name()).show_ui(ui, |ui| {
            for l in Language::ALL {
                ui.selectable_value(language, l, l.name());
            }
        });
    });
    let directory = &mut style.general.new_tab_directory;
    let name = |d| match d {
        NewTabDirectory::Workspace => "~/.cabostty/ws",
        NewTabDirectory::Current => t!("settings.current_directory"),
    };
    row(ui, t!("settings.new_tab_directory"), |ui| {
        egui::ComboBox::from_id_salt("new_tab_directory").width(190.0).selected_text(name(*directory)).show_ui(
            ui,
            |ui| {
                for d in [NewTabDirectory::Workspace, NewTabDirectory::Current] {
                    ui.selectable_value(directory, d, name(d));
                }
            },
        );
    });
    note(ui, t!("settings.new_tab_directory_note"));

    section(ui, "Claude Code");
    ui.checkbox(&mut style.claude.resume, t!("settings.resume"));
    note(ui, t!("settings.resume_note"));
    ui.checkbox(&mut style.claude.notify, t!("settings.notify"));
    if style.claude.notify && denied {
        ui.add(egui::Label::new(RichText::new(t!("settings.notify_denied")).color(ui.visuals().error_fg_color)).wrap());
    } else {
        note(ui, t!("settings.notify_note"));
    }

    section(ui, t!("settings.updates"));
    row(ui, t!("settings.version"), |ui| {
        ui.label(env!("CARGO_PKG_VERSION"));
    });
    ui.checkbox(&mut style.update.auto, t!("settings.auto_update"));
    note(ui, t!("settings.auto_update_note"));
}

/// A small preview of the theme. Returns true when clicked.
fn theme_card(ui: &mut Ui, theme: &Theme, selected: bool, width: f32) -> bool {
    let c = theme.colors();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
    let radius = CornerRadius::same(6);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, c.background);
    let stroke = if selected {
        Stroke::new(2.0, c.accent)
    } else {
        let strength = if response.hovered() { 0.5 } else { 0.2 };
        Stroke::new(1.0, c.background.lerp_to_gamma(c.foreground, strength))
    };
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    let font = FontId::proportional(13.0);
    painter.text(rect.left_top() + vec2(10.0, 9.0), Align2::LEFT_TOP, theme.name, font, c.foreground);
    for (i, color) in c.ansi[1..7].iter().enumerate() {
        painter.circle_filled(pos2(rect.left() + 15.0 + i as f32 * 16.0, rect.bottom() - 15.0), 5.0, *color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).size(12.0).color(ui.visuals().text_color().gamma_multiply(0.6)));
}

/// A label on the left and a control on the right.
fn row(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui)) {
    // A fixed height keeps the label and the control on the same center line.
    let size = vec2(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(size.y);
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn slider(ui: &mut Ui, label: &str, value: &mut f32, range: RangeInclusive<f32>, step: f64) {
    row(ui, label, |ui| {
        ui.spacing_mut().slider_width = 130.0;
        let speed = step / 4.0;
        ui.add_sized([50.0, 24.0], egui::DragValue::new(value).range(range.clone()).speed(speed).max_decimals(2));
        ui.add(egui::Slider::new(value, range).step_by(step).show_value(false).trailing_fill(true));
    });
}

/// Shows the opacity as a transparency in percent, which is easier to understand.
fn transparency(ui: &mut Ui, opacity: &mut f32) {
    let percent = |opacity: f32| ((1.0 - opacity) * 100.0).round();
    let before = percent(*opacity);
    let mut value = before;
    slider(
        ui,
        t!("settings.transparency"),
        &mut value,
        percent(*style::OPACITY.end())..=percent(*style::OPACITY.start()),
        1.0,
    );
    if value != before {
        *opacity = (100.0 - value.round()) / 100.0;
    }
}

fn color(ui: &mut Ui, value: &mut Color32) {
    let mut rgb = [value.r(), value.g(), value.b()];
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *value = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{contrast, visuals};

    /// Backgrounds that the row of pages draws. Only the selected page has one.
    fn page_fills(colors: &Colors, page: Page) -> Vec<Color32> {
        let ctx = egui::Context::default();
        let (theme, visuals) = visuals(colors);
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, visuals);
        let mut settings = Settings { families: BTreeSet::new(), page };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| settings.pages(ui));
        output.textures_delta.clear();
        let fills = output.shapes.drain(..).filter_map(|clipped| match clipped.shape {
            egui::Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => Some(rect.fill),
            _ => None,
        });
        fills.collect()
    }

    #[test]
    fn the_selected_page_stands_out_in_all_themes() {
        for theme in &THEMES {
            let colors = theme.colors();
            // Also with a custom selection that is the same as the window.
            for selection in [colors.selection, colors.sidebar] {
                let colors = Colors { selection, ..colors.clone() };
                let window = visuals(&colors).1.window_fill;
                for page in [Page::Appearance, Page::Colors, Page::General] {
                    let fills = page_fills(&colors, page);
                    assert_eq!(fills.len(), 1, "{}: {fills:?}", theme.name);
                    let ratio = contrast(fills[0], window);
                    assert!(ratio >= 1.25, "{} with {selection:?}: {ratio}", theme.name);
                }
            }
        }
    }
}
