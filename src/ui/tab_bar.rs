//! The row of tabs above the panes: those next to the active tab in its section.

use eframe::egui::{self, FontSelection, Id, Rect, RichText, Sense, Stroke, TextWrapMode, Ui, WidgetText, pos2, vec2};

use super::sidebar::paint_cross;
use crate::app::command::{Command, Destination, Target};
use crate::i18n::t;
use crate::model::{Model, Status, Tab, TabId};
use crate::style::Colors;

const TAB_HEIGHT: f32 = 22.0;
/// All tabs are equally wide, so that a new name does not move the others away from the pointer.
const MAX_WIDTH: f32 = 180.0;
const MIN_WIDTH: f32 = 90.0;
/// Room for the `+` after the last tab.
const PLUS_WIDTH: f32 = 26.0;

/// Draws the row. Changes nothing itself; everything is up to the commands it returns.
pub struct TabBar<'a> {
    pub model: &'a Model,
    pub colors: &'a Colors,
    pub close_armed: Option<Target>,
}

/// What the row keeps from one frame to the next.
#[derive(Clone, Copy, Default, PartialEq)]
struct Memory {
    layout: Option<Layout>,
    /// How far the row is scrolled.
    offset: f32,
    /// The tab whose × got the last click, if that click hit one.
    close_clicked: Option<TabId>,
}

/// Where the active tab is, apart from scrolling.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    active: TabId,
    index: usize,
    tab_width: f32,
    /// Width of the part of the row that shows the tabs.
    view: f32,
}

impl Layout {
    /// The ends of the active tab, from the start of the row.
    fn ends(&self) -> (f32, f32) {
        let left = self.index as f32 * self.tab_width;
        (left, left + self.tab_width)
    }

    fn shows_active(&self, offset: f32) -> bool {
        let (left, right) = self.ends();
        left >= offset - 1.0 && right <= offset + self.view + 1.0
    }
}

impl TabBar<'_> {
    /// Takes no space while there is only one tab to show.
    pub fn show(self, ui: &mut Ui) -> Vec<Command> {
        let tabs = self.model.tabs_beside_active();
        if tabs.len() < 2 {
            return Vec::new();
        }
        let frame = egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(egui::Margin::symmetric(4, 3));
        egui::Panel::top("tab_bar")
            .exact_size(TAB_HEIGHT + 6.0)
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| self.row(ui, &tabs))
            .inner
    }

    fn row(&self, ui: &mut Ui, tabs: &[(usize, &Tab)]) -> Vec<Command> {
        let memory_id = Id::unique("tab bar");
        let mut memory = ui.data(|d| d.get_temp::<Memory>(memory_id)).unwrap_or_default();
        let area = ui.available_rect_before_wrap();
        let room = (area.width() - PLUS_WIDTH).max(0.0);
        let tab_width = (room / tabs.len() as f32).floor().clamp(MIN_WIDTH, MAX_WIDTH);
        let total = tab_width * tabs.len() as f32;
        let view = Rect::from_min_size(area.min, vec2(total.min(room), area.height()));

        let index = tabs.iter().position(|&(i, _)| i == self.model.active).unwrap_or_default();
        let layout = Layout { active: tabs[index].1.id, index, tab_width, view: view.width() };
        // Keep the active tab visible when something changes, but let the user scroll away from it.
        let follow = memory
            .layout
            .is_none_or(|old| old.active != layout.active || (old != layout && old.shows_active(memory.offset)));
        if follow {
            let (left, right) = layout.ends();
            memory.offset = memory.offset.min(left).max(right - layout.view);
        } else if ui.rect_contains_pointer(view) {
            // A mouse wheel that only goes up and down scrolls it too.
            let delta = ui.input(|i| i.smooth_scroll_delta());
            memory.offset -= delta.x + delta.y;
        }
        // Not a `ScrollArea`, because that bounces back from where the row ended in the frame before.
        memory.offset = memory.offset.clamp(0.0, total - view.width());
        memory.layout = Some(layout);

        let mut clicked = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(view), |ui| {
            ui.shrink_clip_rect(view);
            for (n, &(i, tab)) in tabs.iter().enumerate() {
                let left = view.left() + n as f32 * tab_width - memory.offset.round();
                let rect = Rect::from_min_size(pos2(left, view.top()), vec2(tab_width, TAB_HEIGHT));
                if ui.is_rect_visible(rect) {
                    // The highlight of the active tab needs no lines beside it.
                    if n > 0 && n != index && n != index + 1 {
                        let y = rect.shrink2(vec2(0.0, 4.0)).y_range();
                        ui.painter().vline(rect.left(), y, ui.visuals().widgets.noninteractive.bg_stroke);
                    }
                    clicked = self.tab(ui, rect.shrink2(vec2(1.0, 0.0)), i, tab).or(clicked.take());
                }
            }
        });

        let plus = Rect::from_min_size(view.right_top(), vec2(PLUS_WIDTH, TAB_HEIGHT));
        if self.plus(ui, plus) {
            clicked = Some(Command::Open(Destination::WithActive));
        }
        let command = clicked.filter(|command| {
            let close = if let Command::CloseTab(id) = command { Some(*id) } else { None };
            // A click can move the tabs. The second click of a double click must then not hit another one.
            let gone = memory.close_clicked.is_some_and(|id| self.model.tab(id).is_none());
            let again = ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
                || ui.input(|i| i.pointer.button_triple_clicked(egui::PointerButton::Primary));
            if again && (gone || (close.is_some() && close != memory.close_clicked)) {
                return false;
            }
            memory.close_clicked = close;
            true
        });
        ui.data_mut(|d| d.insert_temp(memory_id, memory));
        command.into_iter().collect()
    }

    /// Draws a tab and returns what a click on it does.
    fn tab(&self, ui: &mut Ui, rect: Rect, index: usize, tab: &Tab) -> Option<Command> {
        let colors = self.colors;
        let response = ui.interact(rect, Id::unique(("tab bar tab", tab.id)), Sense::click());
        // Also while the pointer is on the ×.
        let hovered = ui.rect_contains_pointer(rect);
        let active = index == self.model.active;
        if active || hovered {
            let alpha = if active { 28 } else { 12 };
            ui.painter().rect_filled(rect, 4.0, colors.foreground.gamma_multiply_u8(alpha));
        }

        let mut text_rect = Rect::from_min_max(rect.min + vec2(8.0, 0.0), rect.max - vec2(22.0, 0.0));
        if tab.panes.iter().any(|pane| pane.agent && pane.status == Some(Status::Waiting)) {
            ui.painter().circle_filled(text_rect.left_center() + vec2(3.5, 0.0), 3.5, colors.accent);
            text_rect.min.x += 12.0;
        }
        let color = if active || hovered { colors.foreground } else { colors.muted };
        let name = WidgetText::from(RichText::new(tab.label()).color(color));
        let galley = name.into_galley(ui, Some(TextWrapMode::Truncate), text_rect.width(), FontSelection::Default);
        let cut_off = galley.elided;
        ui.painter().galley(pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0), galley, color);

        let armed = self.close_armed == Some(Target::Tab(tab.id));
        if active || hovered || armed {
            let button = Rect::from_center_size(rect.right_center() - vec2(12.0, 0.0), egui::Vec2::splat(16.0));
            let close = ui.interact(button, Id::unique(("tab bar close", tab.id)), Sense::click());
            if close.hovered() {
                ui.painter().rect_filled(button, 4.0, colors.foreground.gamma_multiply(0.15));
            }
            paint_cross(ui.painter(), button.center(), armed, close.hovered(), colors);
            if close.on_hover_text(t!("sidebar.close_tab")).clicked() {
                return Some(Command::CloseTab(tab.id));
            }
        }
        let response = if cut_off { response.on_hover_text(tab.label()) } else { response };
        response.clicked().then_some(Command::Select(index))
    }

    /// Returns whether it was clicked.
    fn plus(&self, ui: &Ui, rect: Rect) -> bool {
        let button = Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0));
        let response = ui.interact(button, Id::unique("tab bar plus"), Sense::click());
        let color = if response.hovered() { self.colors.foreground } else { self.colors.muted };
        if response.hovered() {
            ui.painter().rect_filled(button, 4.0, self.colors.foreground.gamma_multiply(0.15));
        }
        let (center, stroke) = (button.center(), Stroke::new(1.3, color));
        ui.painter().line_segment([center - vec2(4.5, 0.0), center + vec2(4.5, 0.0)], stroke);
        ui.painter().line_segment([center - vec2(0.0, 4.5), center + vec2(0.0, 4.5)], stroke);
        response.on_hover_text(t!("sidebar.new_terminal")).clicked()
    }
}
