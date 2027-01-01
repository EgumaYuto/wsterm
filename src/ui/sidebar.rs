//! The sidebar: sections with their tabs, and the agents running in them.

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{
    self, Color32, DragAndDrop, Key, Painter, PointerButton, Pos2, Rect, RichText, Sense, Stroke, TextStyle,
    TextWrapMode, Ui, WidgetText, pos2, vec2,
};

use super::directory_menu;
use super::icons::Icon;
use crate::app::command::{Command, Destination, Target};
use crate::i18n::t;
use crate::model::{Item, Model, OtherAgent, Pane, Place, Section, Status, Tab};
use crate::process;
use crate::style::Colors;

/// How far a level of the tree is moved to the right. Lines up with the folder of the section above.
const INDENT: f32 = 14.0;

/// Height of a row without details.
const ROW_HEIGHT: f32 = 22.0;

/// Width that the three buttons of a section cover at the right end of its row.
const SECTION_BUTTONS: f32 = 57.0;

/// Near the ends of the list, dragging scrolls it. The height of that area, and of the empty space that shows
/// at the end of a long list to drop things on.
const DRAG_EDGE: f32 = 22.0;
/// Points per second.
const DRAG_SCROLL_SPEED: f32 = 400.0;

/// A name being typed in the sidebar.
pub struct Rename {
    target: Target,
    text: String,
    started: bool,
}

impl Rename {
    pub fn new(target: Target, text: String) -> Self {
        Self { target, text, started: false }
    }

    pub fn target(&self) -> Target {
        self.target
    }
}

/// Where a section or tab is in the list. Includes the panes below a tab.
struct Row {
    target: Target,
    depth: usize,
    rect: Rect,
}

/// Shows where the dragged item will go.
enum Hint {
    /// Between two rows: the left end of the line.
    Line(Pos2),
    /// Inside the section or tab with this row.
    Into(Rect),
}

/// Draws the sidebar. Changes only the name being typed; everything else is up to the commands it returns.
pub struct Sidebar<'a> {
    model: &'a Model,
    colors: &'a Colors,
    close_armed: Option<Target>,
    rename: &'a mut Option<Rename>,
    /// The section, tab or pane being dragged. egui keeps it until the button is released or Escape is pressed.
    dragged: Option<Target>,
    commands: Vec<Command>,
}

impl<'a> Sidebar<'a> {
    pub fn new(
        model: &'a Model,
        colors: &'a Colors,
        close_armed: Option<Target>,
        rename: &'a mut Option<Rename>,
    ) -> Self {
        Self { model, colors, close_armed, rename, dragged: None, commands: Vec::new() }
    }

    pub fn show(mut self, ui: &mut Ui) -> Vec<Command> {
        self.dragged = DragAndDrop::payload::<Target>(ui.ctx()).map(|target| *target);
        let gone = match self.dragged {
            Some(Target::Section(id)) => self.model.section(id).is_none(),
            Some(Target::Tab(id)) => self.model.tab(id).is_none(),
            Some(Target::Pane(id)) => self.model.tab_with(id).is_none(),
            None => false,
        };
        if gone {
            DragAndDrop::clear_payload(ui.ctx());
            self.dragged = None;
        }
        ui.add_space(6.0);
        let heading = RichText::new(t!("sidebar.sections")).color(self.colors.muted).small();
        let heading = WidgetText::from(heading).into_galley(ui, Some(TextWrapMode::Extend), 0.0, TextStyle::Small);
        let fits = ui.horizontal(|ui| {
            let buttons = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(buttons, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if self.top_button(ui, Icon::Plus).on_hover_text(t!("sidebar.new_terminal")).clicked() {
                    self.commands.push(Command::Open(Destination::In(None)));
                }
                let button = self.top_button(ui, Icon::FolderOpen);
                directory_menu::set_button(ui.ctx(), button.rect);
                if button.on_hover_text(t!("sidebar.open_directory")).clicked() {
                    self.commands.push(Command::OpenDirectory(Destination::In(None)));
                }
                if self.top_button(ui, Icon::FolderPlus).on_hover_text(t!("sidebar.new_section")).clicked() {
                    self.commands.push(Command::NewSection(None));
                }
                let fits = heading.size().x <= ui.available_width();
                if fits {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label(heading.clone()));
                }
                fits
            })
            .inner
        });
        // In a narrow sidebar, the heading goes below the buttons instead of under them.
        if !fits.inner {
            ui.label(heading);
        }
        ui.add_space(4.0);

        // Collapsing a section at the end of a long list would scroll the list, and move the section away from
        // the second click of a double click. Keep the height until that click can no longer come.
        let height_id = ui.scope_id().with("list height");
        let height = ui.data(|d| d.get_temp::<f32>(height_id)).filter(|_| {
            let delay = ui.options(|o| o.input_options.max_double_click_delay);
            f64::from(ui.input(|i| i.pointer.time_since_last_click())) < delay
        });
        let view = ui.available_rect_before_wrap();
        let list = egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_min_height(height.unwrap_or_default());
            // Deep levels share an indent, so that names keep some room.
            let limit = ui.available_width() / 2.0;
            let mut rows = Vec::new();
            for (depth, item) in self.model.visible_tree() {
                let mut area = ui.available_rect_before_wrap();
                area.min.x += (depth as f32 * INDENT).min(limit);
                let target = match item {
                    Item::Section(section) => Target::Section(section.id),
                    Item::Tab(_, tab) => Target::Tab(tab.id),
                };
                let scope = ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    if self.dragged == Some(target) {
                        ui.set_opacity(0.5);
                    }
                    match item {
                        Item::Section(section) => self.section(ui, section),
                        Item::Tab(i, tab) => {
                            self.tab(ui, i, tab);
                            self.tab_panes(ui, tab);
                        }
                    }
                });
                rows.push(Row { target, depth, rect: scope.response.rect });
            }
            self.agents(ui);
            self.drag(ui, view, &rows);
        });
        ui.data_mut(|d| d.insert_temp(height_id, list.content_size.y));
        ignore_moved_clicks(ui, egui::Id::unique("sidebar clicks"), self.model, &mut self.commands);
        self.commands
    }

    /// Shows where the dragged item will go, and moves it there when the button is released.
    fn drag(&mut self, ui: &mut Ui, view: Rect, rows: &[Row]) {
        let Some(dragged) = self.dragged else { return };
        // Leave some empty space to drop on, even if the list is longer than the window.
        if ui.min_rect().height() + DRAG_EDGE > view.height() {
            ui.add_space(DRAG_EDGE);
        }
        let Some(pos) = ui.input(|i| i.pointer.latest_pos()).filter(|&pos| view.contains(pos)) else { return };
        self.scroll_at_edge(ui, view, pos.y);
        let gap = ui.spacing().item_spacing.y / 2.0;
        let Some((command, hint)) = self.drop_at(dragged, rows, pos.y, gap) else { return };
        if ui.input(|i| i.pointer.primary_released()) {
            self.commands.push(command);
            return;
        }
        let stroke = Stroke::new(2.0, self.colors.accent);
        match hint {
            Hint::Line(left) => {
                ui.painter().line_segment([left, pos2(ui.max_rect().right(), left.y)], stroke);
            }
            Hint::Into(rect) => {
                ui.painter().rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
            }
        }
    }

    /// Scrolls a long list while something is dragged near its top or bottom.
    fn scroll_at_edge(&self, ui: &Ui, view: Rect, y: f32) {
        if ui.min_rect().height() <= view.height() {
            return;
        }
        let direction = if y < view.top() + DRAG_EDGE {
            1.0
        } else if y > view.bottom() - DRAG_EDGE {
            -1.0
        } else {
            return;
        };
        let step = direction * DRAG_SCROLL_SPEED * ui.input(|i| i.stable_dt).min(0.1);
        ui.scroll_with_delta_animation(vec2(0.0, step), egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }

    /// What dropping at this height does. None if the item cannot go there. `gap` is half the space between rows.
    fn drop_at(&self, dragged: Target, rows: &[Row], y: f32, gap: f32) -> Option<(Command, Hint)> {
        let above = |row: &Row| Hint::Line(row.rect.left_top() - vec2(0.0, gap));
        let below = |row: &Row| Hint::Line(row.rect.left_bottom() + vec2(0.0, gap));
        let over = rows.iter().position(|row| y < row.rect.bottom() + gap);
        let row = over.map(|i| &rows[i]);
        // The first row is never inside a section.
        let end = Hint::Line(pos2(rows.first()?.rect.left(), rows.last()?.rect.bottom() + gap));
        match dragged {
            Target::Tab(id) => {
                let (section, before, hint) = match row {
                    None => (None, None, end),
                    Some(row) => match row.target {
                        Target::Section(section) => (Some(section), None, Hint::Into(row.rect)),
                        Target::Tab(other) if other != id => {
                            let section = self.model.tab(other)?.section;
                            // Such a tab does not list its pane, so it stands in for it.
                            if let [pane] = &self.model.tab(id)?.panes[..]
                                && row.rect.shrink2(vec2(0.0, ROW_HEIGHT / 4.0)).y_range().contains(y)
                            {
                                return Some((Command::MovePane(pane.id, other), Hint::Into(row.rect)));
                            }
                            if y < row.rect.center().y {
                                (section, Some(other), above(row))
                            } else {
                                (section, self.model.tab_after(other), below(row))
                            }
                        }
                        Target::Tab(_) | Target::Pane(_) => return None,
                    },
                };
                Some((Command::MoveTab(id, section, before), hint))
            }
            Target::Section(id) => {
                let (parent, before, hint) = match row {
                    None => {
                        // Sections come before the tabs.
                        let tab = rows.iter().find(|row| row.depth == 0 && matches!(row.target, Target::Tab(_)));
                        (None, None, tab.map_or(end, above))
                    }
                    Some(row) => {
                        let Target::Section(other) = row.target else { return None };
                        if self.model.is_within(Some(other), id) {
                            return None;
                        }
                        let parent = self.model.section(other)?.parent;
                        let edge = row.rect.height() / 4.0;
                        let inside = over.and_then(|i| rows.get(i + 1)).filter(|next| next.depth > row.depth);
                        if y < row.rect.top() + edge {
                            (parent, Some(other), above(row))
                        } else if y < row.rect.bottom() - edge {
                            (Some(other), None, Hint::Into(row.rect))
                        } else {
                            match inside {
                                None => (parent, self.model.section_after(other), below(row)),
                                Some(next @ &Row { target: Target::Section(first), .. }) => {
                                    (Some(other), Some(first), above(next))
                                }
                                Some(_) => (Some(other), None, Hint::Into(row.rect)),
                            }
                        }
                    }
                };
                Some((Command::MoveSection(id, parent, before), hint))
            }
            Target::Pane(id) => match row {
                None => Some((Command::MovePaneToNewTab(id, None), end)),
                Some(row) => {
                    let command = match row.target {
                        Target::Section(section) => Command::MovePaneToNewTab(id, Some(section)),
                        Target::Tab(tab) if self.model.tab_with(id)?.id != tab => Command::MovePane(id, tab),
                        Target::Tab(_) | Target::Pane(_) => return None,
                    };
                    Some((command, Hint::Into(row.rect)))
                }
            },
        }
    }

    /// The row of a section, tab or pane, which can be dragged.
    fn draggable_row(
        &self,
        ui: &mut Ui,
        target: Target,
        active: bool,
        mark: Option<(Mark, Color32)>,
        name: RichText,
    ) -> egui::Response {
        // Not an automatic ID, because that would pass to another row when one above disappears.
        let id = egui::Id::unique(("sidebar row", target));
        let r = row(ui, Some(id), active, mark, name, None, Sense::click_and_drag());
        // Only at the start, so that Escape ends it although the button is still down.
        if r.drag_started_by(PointerButton::Primary) {
            DragAndDrop::set_payload(ui.ctx(), target);
            ui.ctx().request_repaint();
        }
        r
    }

    fn section(&mut self, ui: &mut Ui, section: &Section) {
        let target = Target::Section(section.id);
        if self.rename_field(ui, target) {
            return;
        }
        let collapsed = section.collapsed;
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW_HEIGHT));
        let pointed = self.dragged.is_none() && ui.rect_contains_pointer(area);
        let room = if pointed { area.width() - SECTION_BUTTONS } else { f32::INFINITY };
        let mark = Some((Mark::Section { collapsed, room }, self.colors.muted));
        // Stands in for the row of the active tab. Only the outermost collapsed section shows.
        let active = collapsed && self.model.holds_active(section.id);
        let r = self.draggable_row(ui, target, active, mark, RichText::new(&section.name));
        if pointed {
            let button = self.row_button(ui, r.rect, 1, ("new tab", target), Icon::Plus, false);
            if button.on_hover_text(t!("sidebar.new_tab_inside")).clicked() {
                self.commands.push(Command::Open(Destination::In(Some(section.id))));
            }
            let button = self.row_button(ui, r.rect, 2, ("new section", target), Icon::FolderPlus, false);
            if button.on_hover_text(t!("sidebar.new_section_inside")).clicked() {
                self.commands.push(Command::NewSection(Some(section.id)));
            }
        }
        if self.close_button(ui, r.rect, target) {
            self.commands.push(Command::DeleteSection(section.id));
        }
        let r = r.on_hover_text(t!("sidebar.toggle_section"));
        // The second click of a double click undoes the first one.
        if r.clicked() {
            self.commands.push(Command::ToggleSection(section.id));
        }
        if r.double_clicked() {
            self.commands.push(Command::StartRename(target));
        }
    }

    fn tab(&mut self, ui: &mut Ui, index: usize, tab: &Tab) {
        let target = Target::Tab(tab.id);
        if self.rename_field(ui, target) {
            return;
        }
        let name = RichText::new(tab.label()).strong();
        let r = self.draggable_row(ui, target, index == self.model.active, None, name);
        let close = self.close_button(ui, r.rect, target);
        let r = r.on_hover_text(t!("sidebar.rename_tab"));
        if close {
            self.commands.push(Command::CloseTab(tab.id));
            return;
        }
        if r.clicked() {
            self.commands.push(Command::Select(index));
        }
        if r.double_clicked() {
            self.commands.push(Command::StartRename(target));
        }
    }

    /// Lists the panes of a tab below its row. A single pane shows only while Claude Code runs in it.
    /// The details are in the list of agents.
    fn tab_panes(&mut self, ui: &mut Ui, tab: &Tab) {
        for pane in tab.panes.iter().filter(|p| p.agent || tab.panes.len() > 1) {
            let target = Target::Pane(pane.id);
            let (mark, text) = if pane.agent {
                let (dot, status) = status_look(pane.status, self.colors);
                let parts = [pane.agent_label(), status].into_iter().filter(|s| !s.is_empty());
                ((Mark::Dot, dot), parts.collect::<Vec<_>>().join(" · "))
            } else {
                ((Mark::Icon(Icon::Prompt), self.colors.muted), shell_label(pane))
            };
            let name = RichText::new(text).small().color(self.colors.muted);
            let r = ui.horizontal(|ui| {
                if self.dragged == Some(target) {
                    ui.set_opacity(0.5);
                }
                ui.add_space(8.0);
                self.draggable_row(ui, target, false, Some(mark), name)
            });
            if r.inner.clicked() {
                self.commands.push(Command::Focus(pane.id));
            }
        }
    }

    /// Lists every running Claude Code below a heading that collapses the list: first those in our panes,
    /// whatever their tab, then those outside cabostty.
    fn agents(&mut self, ui: &mut Ui) {
        let model = self.model;
        let statuses = || model.agents().map(|(_, pane)| pane.status).chain(model.others.iter().map(|a| a.status));
        let count = statuses().count();
        if count == 0 {
            return;
        }
        let collapsed = model.agents_collapsed;
        let alert = collapsed && statuses().any(|status| status == Some(Status::Waiting));
        // Opening a session adds a tab, which moves this list. The second click of a double click must not hit
        // what is under the pointer then.
        let attached_id = egui::Id::unique("session attached");
        let (now, delay) = (ui.input(|i| i.time), ui.options(|o| o.input_options.max_double_click_delay));
        let moved = ui.data(|d| d.get_temp::<f64>(attached_id)).is_some_and(|at| now - at < delay);
        ui.add_space(14.0);
        if collapsible_heading(ui, &t!("sidebar.agents", count = count), collapsed, alert, self.colors) && !moved {
            self.commands.push(Command::ToggleAgents);
        }
        if collapsed {
            return;
        }
        ui.add_space(4.0);
        for (tab, pane) in model.agents() {
            self.own_agent(ui, tab, pane, moved);
        }
        for agent in &model.others {
            if self.other_agent(ui, agent) {
                ui.data_mut(|d| d.insert_temp(attached_id, now));
            }
        }
    }

    /// An agent in one of our panes. Clicks do nothing if the list has just `moved`.
    fn own_agent(&mut self, ui: &mut Ui, tab: &Tab, pane: &Pane, moved: bool) {
        let target = Target::Pane(pane.id);
        if self.rename_field(ui, target) {
            return;
        }
        let (dot, status) = status_look(pane.status, self.colors);
        let detail = [status, &pane.title].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let name = RichText::new(tab.agent_name(pane));
        let (mark, detail) = (Some((Mark::Dot, dot)), Some((detail.as_str(), self.colors.muted)));
        let active = self.model.active_term() == Some(pane.id);
        let r = row(ui, None, active, mark, name, detail, Sense::click()).on_hover_text(t!("sidebar.rename_agent"));
        if moved {
            return;
        }
        if r.clicked() {
            self.commands.push(Command::Focus(pane.id));
        }
        if r.double_clicked() {
            self.commands.push(Command::StartRename(target));
        }
    }

    /// An agent outside our panes. Returns true when a click opens its session.
    fn other_agent(&mut self, ui: &mut Ui, agent: &OtherAgent) -> bool {
        let (color, status) = status_look(agent.status, self.colors);
        let (mark, place) = match agent.place {
            Place::Background => (Mark::Icon(Icon::Layers), t!("agent.background")),
            Place::Terminal => (Mark::Icon(Icon::Terminal), t!("agent.terminal")),
        };
        let detail = [status, place].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let detail = Some((detail.as_str(), self.colors.muted));
        let sense = if agent.job.is_some() { Sense::click() } else { Sense::hover() };
        let r = row(ui, None, false, Some((mark, color)), RichText::new(&agent.label), detail, sense);
        // The second click of a double click can hit another agent, because the list has moved.
        let again = r.double_clicked() || r.triple_clicked();
        let job = agent.job.as_ref().filter(|_| r.clicked() && !again);
        if let Some(job) = job {
            self.commands.push(Command::Attach(job.clone()));
        }
        if agent.job.is_some() {
            r.on_hover_text(t!("sidebar.attach"));
        } else if agent.place == Place::Terminal {
            r.on_hover_text(t!("sidebar.open_elsewhere"));
        }
        job.is_some()
    }

    /// While `target` is being renamed, draws the text field and returns true.
    fn rename_field(&mut self, ui: &mut Ui, target: Target) -> bool {
        let Some(rename) = self.rename.as_mut().filter(|r| r.target == target) else { return false };
        let mut output = egui::TextEdit::singleline(&mut rename.text).desired_width(f32::INFINITY).show(ui);
        if !rename.started {
            rename.started = true;
            // A new section can be outside the visible part of the list.
            output.response.scroll_to_me(None);
            output.response.request_focus();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(rename.text.chars().count()));
            output.state.cursor.set_char_range(Some(all));
            output.state.store(ui.ctx(), output.response.id);
        } else if output.response.lost_focus() {
            let rename = self.rename.take().unwrap();
            if !ui.input(|i| i.key_pressed(Key::Escape)) {
                self.commands.push(Command::SetName(target, rename.text));
            }
        }
        true
    }

    /// Shows × at the right end of a row under the pointer, and returns true when it is clicked.
    fn close_button(&self, ui: &mut Ui, row: egui::Rect, target: Target) -> bool {
        let armed = self.close_armed == Some(target);
        if !armed && (self.dragged.is_some() || !ui.rect_contains_pointer(row)) {
            return false;
        }
        let response = self.row_button(ui, row, 0, ("close", target), Icon::Close, armed);
        let is_section = matches!(target, Target::Section(_));
        let text = if is_section { t!("sidebar.delete_section") } else { t!("sidebar.close_tab") };
        response.on_hover_text(text).clicked()
    }

    /// A button beside the heading.
    fn top_button(&self, ui: &mut Ui, icon: Icon) -> egui::Response {
        let (_, button) = ui.allocate_exact_size(vec2(24.0, 20.0), Sense::click());
        icon.paint_button(ui, &button, false, self.colors);
        button
    }

    /// A button over a row. `slot` counts from the right end.
    fn row_button(
        &self,
        ui: &Ui,
        row: Rect,
        slot: u8,
        id: impl egui::AsIdSalt,
        icon: Icon,
        armed: bool,
    ) -> egui::Response {
        // Senses drags too, so that they do not move the row.
        let center = row.right_center() - vec2(12.0 + 18.0 * f32::from(slot), 0.0);
        let rect = Rect::from_center_size(center, egui::Vec2::splat(16.0));
        let response = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
        let colors = self.colors;
        // Cover the end of a long name.
        ui.painter().rect_filled(rect.expand(1.0), 4.0, colors.sidebar.lerp_to_gamma(colors.foreground, 0.12));
        icon.paint_button(ui, &response, armed, colors);
        response
    }
}

/// Drops the commands of a click if it is a later click of a double or triple click, and the first one was on
/// something else: closing a tab or section moves others under the pointer. Call it in every frame, with an `id`
/// for each list.
pub(super) fn ignore_moved_clicks(ui: &Ui, id: egui::Id, model: &Model, commands: &mut Vec<Command>) {
    let button = PointerButton::Primary;
    let (clicked, again) = ui.input(|i| {
        let pointer = &i.pointer;
        (pointer.button_clicked(button), pointer.button_double_clicked(button) || pointer.button_triple_clicked(button))
    });
    if !clicked {
        return;
    }
    let close = commands.iter().find_map(|command| match command {
        Command::CloseTab(id) => Some(Target::Tab(*id)),
        Command::DeleteSection(id) => Some(Target::Section(*id)),
        _ => None,
    });
    // What the × of the last click belongs to, if that click hit one.
    let last = ui.data(|d| d.get_temp::<Option<Target>>(id)).flatten();
    let gone = match last {
        Some(Target::Tab(id)) => model.tab(id).is_none(),
        Some(Target::Section(id)) => model.section(id).is_none(),
        Some(Target::Pane(_)) | None => false,
    };
    if again && (gone || (close.is_some() && close != last)) {
        // A name is complete when its field loses the focus, whatever was clicked.
        commands.retain(|command| matches!(command, Command::SetName(..)));
    } else {
        ui.data_mut(|d| d.insert_temp(id, close));
    }
}

/// Dot color and text for what an agent is doing.
fn status_look(status: Option<Status>, colors: &Colors) -> (Color32, &'static str) {
    match status {
        Some(Status::Working) => (colors.ansi[4], t!("agent.working")),
        Some(Status::Waiting) => (colors.accent, t!("agent.waiting")),
        Some(Status::Idle) => (colors.ansi[2], t!("agent.idle")),
        None => (colors.muted, ""),
    }
}

/// Name of a pane without an agent: its terminal title, or else its directory.
fn shell_label(pane: &Pane) -> String {
    match pane.title.as_str() {
        "" => pane.cwd.as_deref().map_or_else(|| "~".into(), process::dir_name),
        title => title.to_owned(),
    }
}

/// What stands before a name. The shapes of agents differ, so that the color is free for the status.
#[derive(Clone, Copy)]
enum Mark {
    /// Shows whether the section is collapsed, and a folder. In a narrow sidebar, leaves out what does not fit in
    /// the `room` from the left end of the row to the buttons.
    Section {
        collapsed: bool,
        room: f32,
    },
    /// An agent in one of our panes.
    Dot,
    Icon(Icon),
}

impl Mark {
    /// How far the name is moved to the right.
    fn width(self) -> f32 {
        if matches!(self, Self::Section { .. }) { 27.0 } else { 14.0 }
    }

    fn paint(self, painter: &Painter, center: Pos2, color: Color32) {
        match self {
            Self::Section { collapsed, room } => {
                if room >= 14.0 {
                    Icon::disclosure(collapsed).paint(painter, center, color);
                }
                if room >= 29.0 {
                    Icon::Folder.paint(painter, center + vec2(13.0, 0.0), color);
                }
            }
            Self::Dot => {
                painter.circle_filled(center, 3.5, color);
            }
            Self::Icon(icon) => icon.paint(painter, center, color),
        }
    }
}

/// A heading that shows whether its list is collapsed. An `alert` gives it the accent color.
/// Returns true when it is clicked.
fn collapsible_heading(ui: &mut Ui, text: &str, collapsed: bool, alert: bool, colors: &Colors) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
    let color = match (alert, response.hovered()) {
        (true, _) => colors.accent,
        (false, true) => colors.foreground,
        (false, false) => colors.muted,
    };
    Icon::disclosure(collapsed).paint(ui.painter(), pos2(rect.left() + 4.0, rect.center().y), color);
    let label = egui::Label::new(RichText::new(text).color(color).small()).truncate().selectable(false);
    let text_rect = rect.with_min_x(rect.left() + 12.0);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(text_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.add(label);
        },
    );
    response.clicked()
}

/// One sidebar row, with a colored mark before the name if given. Long text is truncated.
/// It lights up under the pointer only if it senses clicks. Without an ID, it gets one from its position.
fn row(
    ui: &mut Ui,
    id: Option<egui::Id>,
    active: bool,
    mark: Option<(Mark, Color32)>,
    name: RichText,
    detail: Option<(&str, Color32)>,
    sense: Sense,
) -> egui::Response {
    let detail = detail.filter(|(d, _)| !d.is_empty());
    let height = if detail.is_some() { 36.0 } else { ROW_HEIGHT };
    let (auto_id, rect) = ui.allocate_space(vec2(ui.available_width(), height));
    let response = ui.interact(rect, id.unwrap_or(auto_id), sense);
    if active || (response.hovered() && sense.senses_click()) {
        let alpha = if active { 28 } else { 12 };
        ui.painter().rect_filled(rect, 4.0, ui.visuals().text_color().gamma_multiply_u8(alpha));
    }
    let detail = detail.map(|(text, muted)| RichText::new(text).small().color(muted));
    // The heights depend on the font, so center the text.
    let (name_height, detail_height) = ui.ctx().fonts_mut(|fonts| {
        let mut height = |text: &RichText| text.font_height(fonts, ui.style());
        (height(&name), detail.as_ref().map_or(0.0, height))
    });
    let mut inner = rect.shrink2(vec2(6.0, 0.0));
    inner.min.y = rect.center().y - (name_height + detail_height) / 2.0;
    if let Some((mark, color)) = mark {
        mark.paint(ui.painter(), inner.left_top() + vec2(4.0, name_height / 2.0), color);
        inner.min.x += mark.width();
    }
    // Not the layout of `ui`, which centers the text again in some rows.
    let layout = egui::Layout::top_down(egui::Align::Min);
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(layout), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(egui::Label::new(name).truncate().selectable(false));
        if let Some(detail) = detail {
            ui.add(egui::Label::new(detail).truncate().selectable(false));
        }
    });
    response
}
