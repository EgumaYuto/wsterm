//! The panes of a tab, side by side, with dividers to change their widths.

use std::collections::HashMap;

use eframe::egui::{self, Sense, Ui, vec2};

use crate::app::command::Command;
use crate::model::{Tab, TermId};
use crate::style::Style;
use crate::terminal::session::Session;
use crate::terminal::view::TermView;
use crate::ui::notices;

const DIVIDER: f32 = 5.0;
const MIN_WIDTH: f32 = 60.0;

/// Draws the panes. Terminals are resized and get input here; everything else is up to the commands it returns.
pub struct Panes<'a> {
    pub tab: &'a Tab,
    pub sessions: &'a mut HashMap<TermId, Session>,
    pub views: &'a mut HashMap<TermId, TermView>,
    pub style: &'a Style,
    pub font_size: f32,
    /// False while something else gets the key input, such as a rename.
    pub focused: bool,
}

impl Panes<'_> {
    pub fn show(self, ui: &mut Ui) -> Vec<Command> {
        let mut commands = Vec::new();
        let panes = &self.tab.panes;
        let area = ui.available_rect_before_wrap();
        let count = panes.len();
        let total: f32 = panes.iter().map(|p| p.width).sum();
        let scale = (area.width() - DIVIDER * (count - 1) as f32).max(1.0) / total;

        let mut left = area.left();
        let mut rects = Vec::new();
        for pane in panes {
            let size = vec2(pane.width * scale, area.height());
            rects.push(egui::Rect::from_min_size(egui::pos2(left, area.top()), size));
            left += size.x + DIVIDER;
        }
        // The command runs after drawing, but the clicked pane already gets the input of this frame.
        let mut active = self.tab.active;
        if ui.input(|i| i.pointer.primary_pressed())
            && let Some(clicked) = rects.iter().position(|&r| ui.rect_contains_pointer(r))
        {
            active = clicked;
            commands.push(Command::Focus(panes[clicked].id));
        }
        for (i, (pane, &rect)) in panes.iter().zip(&rects).enumerate() {
            let active = i == active;
            if let (Some(session), Some(view)) = (self.sessions.get_mut(&pane.id), self.views.get_mut(&pane.id)) {
                ui.scope_builder(egui::UiBuilder::new().id_salt(pane.id).max_rect(rect), |ui| {
                    if let Some(unresumed) = &pane.unresumed
                        && notices::unresumed(ui, unresumed)
                    {
                        commands.push(Command::CopyUnresumed(pane.id));
                    }
                    view.show(ui, session, self.style, self.font_size, self.focused && active);
                });
            }
            if active && count > 1 {
                let stroke = egui::Stroke::new(1.0, self.style.colors.accent);
                ui.painter().hline(rect.x_range(), rect.top() + 0.5, stroke);
            }
        }

        for i in 1..count {
            let (before, after) = (&panes[i - 1], &panes[i]);
            let gap = egui::Rect::from_x_y_ranges(rects[i - 1].right()..=rects[i].left(), area.y_range());
            let response = ui.interact(gap, ui.scope_id().with(("divider", after.id)), Sense::click_and_drag());
            let response = response.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
            let colors = &self.style.colors;
            let strength = if response.hovered() || response.dragged() { 0.4 } else { 0.15 };
            let color = colors.background.lerp_to_gamma(colors.foreground, strength);
            ui.painter().vline(gap.center().x, gap.y_range(), egui::Stroke::new(1.0, color));
            if response.double_clicked() {
                commands.push(Command::SetWidths(panes.iter().map(|p| (p.id, 1.0)).collect()));
                break;
            }
            if response.dragged() {
                let both = before.width + after.width;
                let min = (MIN_WIDTH / scale).min(both / 2.0);
                let width = (before.width + response.drag_delta().x / scale).clamp(min, both - min);
                commands.push(Command::SetWidths(vec![(before.id, width), (after.id, both - width)]));
            }
        }
        commands
    }
}
