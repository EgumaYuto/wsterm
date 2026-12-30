//! Settings window. It edits a `Style`; `App` applies and saves the result.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use eframe::egui::{self, Color32, Ui};

use crate::style::{self, Style};

pub struct Settings {
    /// Installed monospaced font families.
    families: BTreeSet<String>,
}

#[derive(Default)]
pub struct Response {
    pub changed: bool,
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
        Self { families: families.filter(|n| !n.starts_with('.')).collect() }
    }

    /// `editable` is false while the file has a mistake, so that saving cannot damage it.
    pub fn show(&self, ctx: &egui::Context, style: &mut Style, editable: bool) -> Response {
        let mut response = Response::default();
        let before = style.clone();
        let mut open = true;
        egui::Window::new("設定")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(190.0, 260.0))
            .show(ctx, |ui| {
                if !editable {
                    ui.label("設定ファイルに誤りがあるため、ここでは変更できません。ファイルを直してください。");
                }
                ui.add_enabled_ui(editable, |ui| self.fields(ui, style));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(editable, egui::Button::new("既定値に戻す")).clicked() {
                        *style = Style::default();
                    }
                    response.open_file = ui.button("ファイルを開く").clicked();
                });
            });
        response.changed = *style != before;
        response.close = !open;
        response
    }

    fn fields(&self, ui: &mut Ui, style: &mut Style) {
        egui::Grid::new("settings").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            let font = &mut style.font;
            ui.label("フォント");
            egui::ComboBox::from_id_salt("family").width(220.0).selected_text(font.family.clone()).show_ui(ui, |ui| {
                for name in &self.families {
                    ui.selectable_value(&mut font.family, name.clone(), name);
                }
            });
            ui.end_row();
            slider(ui, "文字サイズ", &mut font.size, style::FONT_SIZE, 0.5);
            slider(ui, "行の高さ", &mut font.line_height, style::LINE_HEIGHT, 0.05);
            slider(ui, "余白", &mut style.layout.padding, style::PADDING, 1.0);
            slider(ui, "サイドバーの幅", &mut style.layout.sidebar_width, style::SIDEBAR_WIDTH, 10.0);

            let colors = &mut style.colors;
            slider(ui, "背景の不透明度", &mut colors.background_opacity, style::OPACITY, 0.05);
            for (label, value) in [
                ("文字", &mut colors.foreground),
                ("背景", &mut colors.background),
                ("カーソル", &mut colors.cursor),
                ("選択範囲", &mut colors.selection),
                ("サイドバー", &mut colors.sidebar),
                ("Claude と通知", &mut colors.accent),
                ("補助の文字", &mut colors.muted),
            ] {
                ui.label(label);
                color(ui, value);
                ui.end_row();
            }
            ui.label("ANSI 16 色");
            ui.vertical(|ui| {
                for row in colors.ansi.chunks_mut(8) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().interact_size.x = 24.0;
                        row.iter_mut().for_each(|c| color(ui, c));
                    });
                }
            });
            ui.end_row();

            ui.label("自動アップデート");
            ui.checkbox(&mut style.update.auto, "次の起動から反映");
            ui.end_row();
        });
    }
}

fn slider(ui: &mut Ui, label: &str, value: &mut f32, range: RangeInclusive<f32>, step: f64) {
    ui.label(label);
    ui.add(egui::Slider::new(value, range).step_by(step));
    ui.end_row();
}

fn color(ui: &mut Ui, value: &mut Color32) {
    let mut rgb = [value.r(), value.g(), value.b()];
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *value = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    }
}
