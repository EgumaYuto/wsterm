//! The sidebar: workspaces, and the agents running in them.

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, Key, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::app::command::{Command, Target};
use crate::i18n::t;
use crate::model::{Model, Place, Status, Workspace};
use crate::style::Colors;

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

/// Draws the sidebar. Changes only the name being typed; everything else is up to the commands it returns.
pub struct Sidebar<'a> {
    model: &'a Model,
    colors: &'a Colors,
    close_armed: Option<Target>,
    rename: &'a mut Option<Rename>,
    commands: Vec<Command>,
}

impl<'a> Sidebar<'a> {
    pub fn new(
        model: &'a Model,
        colors: &'a Colors,
        close_armed: Option<Target>,
        rename: &'a mut Option<Rename>,
    ) -> Self {
        Self { model, colors, close_armed, rename, commands: Vec::new() }
    }

    pub fn show(mut self, ui: &mut Ui) -> Vec<Command> {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("sidebar.workspaces")).color(self.colors.muted).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("+").on_hover_text(t!("sidebar.new_terminal")).clicked() {
                    self.commands.push(Command::Open);
                }
                if ui.small_button("📂").on_hover_text(t!("sidebar.open_directory")).clicked() {
                    self.commands.push(Command::OpenDirectory);
                }
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, ws) in self.model.workspaces.iter().enumerate() {
                self.workspace(ui, i, ws);
                self.workspace_agents(ui, ws);
            }
            self.agents(ui);
            self.others(ui);
        });
        self.commands
    }

    fn workspace(&mut self, ui: &mut Ui, index: usize, ws: &Workspace) {
        let target = Target::Workspace(ws.id);
        if self.rename_field(ui, target) {
            return;
        }
        let name = RichText::new(ws.label()).strong();
        let r = row(ui, index == self.model.active, None, name, None, Sense::click());
        let close = self.close_button(ui, r.rect, target);
        let r = r.on_hover_text(t!("sidebar.rename_workspace"));
        if close {
            self.commands.push(Command::CloseWorkspace(ws.id));
            return;
        }
        if r.clicked() {
            self.commands.push(Command::Select(index));
        }
        if r.double_clicked() {
            self.commands.push(Command::StartRename(target));
        }
    }

    /// Lists what runs in a workspace, below its row. The details are in the list of agents.
    fn workspace_agents(&mut self, ui: &mut Ui, ws: &Workspace) {
        for pane in ws.panes.iter().filter(|p| p.agent) {
            let (dot, status) = status_look(pane.status, self.colors);
            let text =
                [pane.agent_label(), status].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let name = RichText::new(text).small().color(self.colors.muted);
            let r = ui.horizontal(|ui| {
                ui.add_space(8.0);
                row(ui, false, Some((Mark::Dot, dot)), name, None, Sense::click())
            });
            if r.inner.clicked() {
                self.commands.push(Command::Focus(pane.id));
            }
        }
    }

    /// Lists every running Claude Code, whatever its workspace.
    fn agents(&mut self, ui: &mut Ui) {
        let mut agents = self.model.agents().peekable();
        if agents.peek().is_none() {
            return;
        }
        ui.add_space(14.0);
        ui.label(RichText::new(t!("sidebar.agents")).color(self.colors.muted).small());
        ui.add_space(4.0);
        let active = self.model.active_term();
        for (ws, pane) in agents {
            let target = Target::Pane(pane.id);
            if self.rename_field(ui, target) {
                continue;
            }
            let (dot, status) = status_look(pane.status, self.colors);
            let detail = [status, &pane.title].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let name = RichText::new(pane.own_name().unwrap_or(ws.label()));
            let (mark, detail) = (Some((Mark::Dot, dot)), Some((detail.as_str(), self.colors.muted)));
            let r = row(ui, active == Some(pane.id), mark, name, detail, Sense::click())
                .on_hover_text(t!("sidebar.rename_agent"));
            if r.clicked() {
                self.commands.push(Command::Focus(pane.id));
            }
            if r.double_clicked() {
                self.commands.push(Command::StartRename(target));
            }
        }
    }

    /// Lists every Claude Code that runs outside our panes, below a heading that collapses the list.
    fn others(&mut self, ui: &mut Ui) {
        let others = &self.model.others;
        if others.is_empty() {
            return;
        }
        let collapsed = self.model.others_collapsed;
        ui.add_space(14.0);
        if collapsible_heading(ui, &t!("sidebar.other_agents", count = others.len()), collapsed, self.colors) {
            self.commands.push(Command::ToggleOthers);
        }
        if collapsed {
            return;
        }
        ui.add_space(4.0);
        for agent in others {
            let (color, status) = status_look(agent.status, self.colors);
            let (mark, place) = match agent.place {
                Place::Background => (Mark::Background, t!("agent.background")),
                Place::Terminal => (Mark::Terminal, t!("agent.terminal")),
            };
            let detail = [status, place].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let detail = Some((detail.as_str(), self.colors.muted));
            let sense = if agent.job.is_some() { Sense::click() } else { Sense::hover() };
            let r = row(ui, false, Some((mark, color)), RichText::new(&agent.label), detail, sense);
            // A new workspace moves this list, so the second click of a double click can hit another agent.
            let again = r.double_clicked() || r.triple_clicked();
            if let Some(job) = agent.job.as_ref().filter(|_| r.clicked() && !again) {
                self.commands.push(Command::Attach(job.clone()));
            }
            if agent.job.is_some() {
                r.on_hover_text(t!("sidebar.attach"));
            } else if agent.place == Place::Terminal {
                r.on_hover_text(t!("sidebar.open_elsewhere"));
            }
        }
    }

    /// While `target` is being renamed, draws the text field and returns true.
    fn rename_field(&mut self, ui: &mut Ui, target: Target) -> bool {
        let Some(rename) = self.rename.as_mut().filter(|r| r.target == target) else { return false };
        let mut output = egui::TextEdit::singleline(&mut rename.text).desired_width(f32::INFINITY).show(ui);
        if !rename.started {
            rename.started = true;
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
        if !armed && !ui.rect_contains_pointer(row) {
            return false;
        }
        let rect = egui::Rect::from_center_size(row.right_center() - vec2(12.0, 0.0), egui::Vec2::splat(16.0));
        let response = ui.interact(rect, ui.scope_id().with(("close", target)), Sense::click());
        let colors = self.colors;
        // Cover the end of a long name.
        ui.painter().rect_filled(rect.expand(1.0), 4.0, colors.sidebar.lerp_to_gamma(colors.foreground, 0.12));
        if response.hovered() {
            ui.painter().rect_filled(rect, 4.0, colors.foreground.gamma_multiply(0.15));
        }
        let color = match (armed, response.hovered()) {
            (true, _) => colors.accent,
            (false, true) => colors.foreground,
            (false, false) => colors.muted,
        };
        let cross = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(7.0));
        let stroke = egui::Stroke::new(1.3, color);
        ui.painter().line_segment([cross.left_top(), cross.right_bottom()], stroke);
        ui.painter().line_segment([cross.right_top(), cross.left_bottom()], stroke);
        response.on_hover_text(t!("sidebar.close_workspace")).clicked()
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

/// What stands before the name of an agent. The shapes differ, so that the color is free for the status.
#[derive(Clone, Copy)]
enum Mark {
    /// In one of our panes.
    Dot,
    /// Two stacked sheets.
    Background,
    /// A window with a prompt.
    Terminal,
}

impl Mark {
    fn paint(self, painter: &Painter, center: Pos2, color: Color32) {
        let stroke = Stroke::new(1.2, color);
        let at = |x: f32, y: f32| center + vec2(x, y);
        match self {
            Self::Dot => {
                painter.circle_filled(center, 3.5, color);
            }
            Self::Background => {
                painter.rect_filled(Rect::from_min_max(at(-5.0, -1.5), at(2.0, 4.5)), 1.0, color);
                painter.add(Shape::line(vec![at(-2.5, -4.0), at(4.5, -4.0), at(4.5, 2.0)], stroke));
            }
            Self::Terminal => {
                let window = Rect::from_min_max(at(-5.5, -4.5), at(5.5, 4.5));
                painter.rect_stroke(window, 1.5, stroke, egui::StrokeKind::Inside);
                painter.add(Shape::line(vec![at(-2.5, -2.0), at(-0.5, 0.0), at(-2.5, 2.0)], stroke));
                painter.line_segment([at(0.5, 2.0), at(3.0, 2.0)], stroke);
            }
        }
    }
}

/// A heading with a triangle that points down while its list shows. Returns true when it is clicked.
fn collapsible_heading(ui: &mut Ui, text: &str, collapsed: bool, colors: &Colors) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
    let color = if response.hovered() { colors.foreground } else { colors.muted };
    let c = pos2(rect.left() + 4.0, rect.center().y);
    let triangle = if collapsed {
        [c + vec2(-2.0, -3.5), c + vec2(2.5, 0.0), c + vec2(-2.0, 3.5)]
    } else {
        [c + vec2(-3.5, -2.0), c + vec2(3.5, -2.0), c + vec2(0.0, 2.5)]
    };
    ui.painter().add(Shape::convex_polygon(triangle.into(), color, Stroke::NONE));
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
/// It lights up under the pointer only if it senses clicks.
fn row(
    ui: &mut Ui,
    active: bool,
    mark: Option<(Mark, Color32)>,
    name: RichText,
    detail: Option<(&str, Color32)>,
    sense: Sense,
) -> egui::Response {
    let detail = detail.filter(|(d, _)| !d.is_empty());
    let height = if detail.is_some() { 36.0 } else { 22.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    if active || (response.hovered() && sense.senses_click()) {
        let alpha = if active { 28 } else { 12 };
        ui.painter().rect_filled(rect, 4.0, ui.visuals().text_color().gamma_multiply_u8(alpha));
    }
    let mut inner = rect.shrink2(vec2(6.0, 2.0));
    if let Some((mark, color)) = mark {
        mark.paint(ui.painter(), inner.left_top() + vec2(4.0, 9.0), color);
        inner.min.x += 14.0;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(egui::Label::new(name).truncate().selectable(false));
        if let Some((detail, muted)) = detail {
            ui.add(egui::Label::new(RichText::new(detail).small().color(muted)).truncate().selectable(false));
        }
    });
    response
}
