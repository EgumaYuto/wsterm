//! The whole window: sidebar, panes and shortcuts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::vte::ansi::Rgb;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, RichText, Sense, Ui, vec2};

use crate::i18n::{self, t};
use crate::model::{Model, Status, TermId, Workspace, WsId};
use crate::process;
use crate::session::{Session, Size};
use crate::settings::{self, Settings};
use crate::state::{State, Store};
use crate::style::{self, Style};
use crate::update::{self, Update, Updater};
use crate::view::{self, TermView};

const POLL: Duration = Duration::from_millis(700);

fn settings_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("settings")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Workspace(WsId),
    Pane(TermId),
}

/// What the update button shows.
enum UpdateState {
    Idle,
    Checking,
    UpToDate(Instant),
    Downloading(String),
    Ready(Update),
}

struct Rename {
    target: Target,
    text: String,
    started: bool,
}

/// Directories that hold the files the app reads and writes. Tests use temporary ones.
struct Paths {
    /// Holds the configuration, the saved state and the first workspace. None if `HOME` is not set.
    home: Option<PathBuf>,
    claude: Option<PathBuf>,
}

pub struct App {
    paths: Paths,
    model: Model,
    sessions: HashMap<TermId, Session>,
    views: HashMap<TermId, TermView>,
    next_id: TermId,
    tx: mpsc::Sender<(TermId, TermEvent)>,
    rx: mpsc::Receiver<(TermId, TermEvent)>,
    last_poll: Instant,
    rename: Option<Rename>,
    /// Terminal the user tried to close while its agent was running, and when. A second try closes it.
    close_armed: Option<(Target, Instant)>,
    error: Option<String>,
    style: Style,
    /// Contents of the configuration file when last read.
    config: Option<String>,
    config_error: Option<String>,
    /// False while the configuration file cannot be read or has a mistake.
    config_valid: bool,
    settings: Option<Settings>,
    /// Changed in the settings but not saved yet.
    unsaved_style: bool,
    /// Offset from the configured font size (⌘+ / ⌘-).
    zoom: f32,
    /// None if another cabostty is using the state; then nothing is restored or saved.
    store: Option<Store>,
    /// None if this instance cannot update the app.
    updater: Option<Updater>,
    update: UpdateState,
    /// The user asked for the check in progress, so report it if it fails.
    check_requested: bool,
    /// When the user asked to update while an agent was running. A second click updates.
    update_armed: Option<Instant>,
    relaunch: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self::start(&cc.egui_ctx, Paths { home, claude: process::claude_dir() })
    }

    /// Needs no window, so that tests can call it.
    fn start(ctx: &egui::Context, paths: Paths) -> Self {
        // Use Cmd +/- for the terminal font size, not to zoom the whole window.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            paths,
            model: Model::default(),
            sessions: HashMap::new(),
            views: HashMap::new(),
            next_id: 0,
            tx,
            rx,
            last_poll: Instant::now(),
            rename: None,
            close_armed: None,
            error: None,
            style: Style::default(),
            config: None,
            config_error: None,
            config_valid: true,
            settings: None,
            unsaved_style: false,
            zoom: 0.0,
            store: None,
            updater: None,
            update: UpdateState::Idle,
            check_requested: false,
            update_armed: None,
            relaunch: false,
        };
        app.apply_style(ctx, Style::default(), true);
        app.reload_config(ctx);
        app.restore(ctx);
        // Only the instance that owns the state updates, so that two never replace the app at once.
        if app.store.is_some() {
            let wake = ctx.clone();
            app.updater = Updater::start(app.style.update.auto, move || wake.request_repaint());
        }
        if !app.model.workspaces.is_empty() {
            return app;
        }
        app.open(ctx, app.paths.home.as_deref().map(first_dir), true);
        app
    }

    /// Applies the configuration file if it changed. Keeps the current style if it has a mistake.
    fn reload_config(&mut self, ctx: &egui::Context) {
        if self.unsaved_style {
            return;
        }
        let text = match style::read(self.paths.home.as_deref()) {
            Ok(text) => text,
            Err(e) => {
                self.config_error = Some(t!("error.config_read", error = e));
                self.config = None;
                self.config_valid = false;
                return;
            }
        };
        if self.config.as_ref() == Some(&text) {
            return;
        }
        let parsed = style::parse(&text);
        self.config_valid = parsed.is_ok();
        match parsed {
            Ok(style) => {
                let font_changed = style.font.family != self.style.font.family || self.config_error.is_some();
                self.apply_style(ctx, style, font_changed);
            }
            Err(e) => self.config_error = Some(t!("error.config_invalid", error = e)),
        }
        self.config = Some(text);
    }

    fn apply_style(&mut self, ctx: &egui::Context, style: Style, load_fonts: bool) {
        i18n::set(style.general.language);
        self.config_error = if load_fonts { view::install_fonts(ctx, &style.font.family).err() } else { None };
        let c = &style.colors;
        let light = c.sidebar.intensity() > 0.5;
        let (theme, mut visuals) = if light {
            (egui::Theme::Light, egui::Visuals::light())
        } else {
            (egui::Theme::Dark, egui::Visuals::dark())
        };
        visuals.window_fill = c.sidebar;
        // Derive buttons, sliders and borders from the theme instead of egui's grays.
        let tint = |t| c.sidebar.lerp_to_gamma(c.foreground, t);
        visuals.extreme_bg_color = tint(0.06);
        visuals.window_stroke.color = tint(0.2);
        let w = &mut visuals.widgets;
        w.noninteractive.bg_stroke.color = tint(0.12);
        for (state, fill) in
            [(&mut w.inactive, 0.12), (&mut w.hovered, 0.2), (&mut w.active, 0.28), (&mut w.open, 0.16)]
        {
            state.bg_fill = tint(fill);
            state.weak_bg_fill = tint(fill);
            state.bg_stroke = egui::Stroke::NONE;
            state.fg_stroke.color = c.foreground;
            state.corner_radius = egui::CornerRadius::same(6);
        }
        visuals.panel_fill = c.sidebar.gamma_multiply(c.background_opacity);
        visuals.override_text_color = Some(c.foreground);
        visuals.selection.bg_fill = c.selection;
        visuals.selection.stroke.color = c.foreground;
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, visuals);
        self.style = style;
        ctx.request_repaint();
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(settings) = &mut self.settings else { return };
        let mut style = self.style.clone();
        let window = egui::ViewportBuilder::default()
            .with_title(t!("settings.window"))
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_inner_size(settings::SIZE)
            .with_min_inner_size(settings::SIZE)
            .with_minimize_button(false)
            .with_maximize_button(false);
        let response = ctx
            .show_viewport_immediate(settings_id(), window, |ui, _| settings.show(ui, &mut style, self.config_valid));
        if response.changed {
            let font_changed = style.font.family != self.style.font.family;
            self.apply_style(ctx, style, font_changed);
            self.unsaved_style = true;
        }
        if response.close {
            self.settings = None;
        }
        // Save once a slider or color is released, not on every step of the drag.
        if self.unsaved_style && (!response.dragging || response.close) {
            self.save_style();
        }
        if response.open_file
            && let Err(e) = style::open_in_editor(self.paths.home.as_deref())
        {
            self.error = Some(t!("error.config_open", error = e));
        }
    }

    fn save_style(&mut self) {
        self.unsaved_style = false;
        match style::write(self.paths.home.as_deref(), &self.style) {
            Ok(text) => self.config = Some(text),
            Err(e) => self.error = Some(t!("error.settings_save", error = e)),
        }
    }

    fn font_size(&self) -> f32 {
        (self.style.font.size + self.zoom).clamp(*style::FONT_SIZE.start(), *style::FONT_SIZE.end())
    }

    fn zoom_by(&mut self, step: f32) {
        self.zoom = self.font_size() + step - self.style.font.size;
        self.zoom = self.font_size() - self.style.font.size;
    }

    /// Reopens the previous workspaces. Shells start fresh, and Claude Code resumes its sessions.
    fn restore(&mut self, ctx: &egui::Context) {
        let state = match self.paths.home.as_deref().map(|home| Store::open(&Store::dir_in(home))) {
            Some(Ok(Some(store))) => self.store.insert(store).load(),
            Some(Err(e)) => Err(e),
            Some(Ok(None)) | None => return,
        };
        let state = state.unwrap_or_else(|e| {
            self.error = Some(t!("error.restore", error = e));
            State::default()
        });
        self.zoom = state.zoom;
        let mut active = None;
        for (i, saved) in state.workspaces.into_iter().enumerate() {
            let mut opened = Vec::new();
            let mut widths = Vec::new();
            for pane in saved.panes {
                let exists = pane.cwd.as_ref().is_some_and(|d| d.is_dir());
                // If the directory is gone, use its closest remaining parent.
                let cwd = pane.cwd.and_then(|d| d.ancestors().find(|p| p.is_dir()).map(PathBuf::from));
                if let Some(id) = self.open(ctx, cwd, opened.is_empty()) {
                    self.model.rename_agent(id, pane.agent_name.as_deref().unwrap_or_default());
                    opened.push(id);
                    widths.push((id, pane.width));
                    // Claude Code finds a session only from the directory it belongs to.
                    if self.style.claude.resume && exists {
                        self.resume(id, pane.session);
                    }
                }
            }
            // Opening a pane halves the one before it, so set the widths once all are open.
            for (id, width) in widths {
                if let Some(pane) = self.model.pane_mut(id)
                    && width.is_finite()
                    && width > 0.0
                {
                    pane.width = width;
                }
            }
            let Some(&id) = opened.get(saved.active).or(opened.last()) else { continue };
            self.model.focus(id);
            let ws = &mut self.model.workspaces[self.model.active];
            ws.name = saved.name;
            if let Some(dir) = &ws.panes[ws.active].cwd {
                ws.auto_name = process::auto_name(dir);
            }
            if i == state.active {
                active = Some(self.model.active);
            }
        }
        self.model.select(active.unwrap_or(0));
    }

    /// Types the command into the shell, so that aliases work and the shell remains after Claude Code exits.
    fn resume(&mut self, id: TermId, session: Option<String>) {
        let command = self.paths.claude.as_deref().zip(session.as_deref());
        let Some(command) = command.and_then(|(dir, id)| process::resume_command_in(dir, id)) else { return };
        if let (Some(pane), Some(s)) = (self.model.pane_mut(id), self.sessions.get(&id)) {
            s.write(format!("{command}\r").into_bytes());
            pane.session = session;
            pane.resuming = Some(Instant::now());
        }
    }

    fn save(&mut self) {
        // Keep the previous state if we are empty only because no shell could start.
        if self.model.workspaces.is_empty() && self.error.is_some() {
            return;
        }
        if let Some(store) = &mut self.store
            && let Err(e) = store.save(State::capture(&self.model, self.zoom))
        {
            self.error = Some(t!("error.save", error = e));
        }
    }

    fn open(&mut self, ctx: &egui::Context, cwd: Option<PathBuf>, new_workspace: bool) -> Option<TermId> {
        self.next_id += 1;
        let id = self.next_id;
        let size = self
            .model
            .active_term()
            .and_then(|t| self.sessions.get(&t))
            .map_or(Size { cols: 100, rows: 30, cell_w: 8, cell_h: 16 }, |s| s.size);
        let name = cwd.as_deref().map_or_else(|| "~".into(), process::auto_name);
        let wake = ctx.clone();
        match Session::spawn(id, cwd.clone(), size, self.tx.clone(), Arc::new(move || wake.request_repaint())) {
            Ok(session) => {
                self.sessions.insert(id, session);
                self.views.insert(id, TermView::default());
                if new_workspace {
                    self.model.open_in_new_workspace(id, &name);
                } else {
                    self.model.split_active(id);
                }
                if let Some(pane) = self.model.pane_mut(id) {
                    pane.cwd = cwd;
                }
                Some(id)
            }
            Err(e) => {
                self.error = Some(t!("error.shell", error = e));
                None
            }
        }
    }

    /// Lets the user choose a directory and opens it in a new workspace. Blocks until the dialog closes.
    fn open_directory(&mut self, ctx: &egui::Context) {
        let mut dialog =
            rfd::FileDialog::new().set_title(t!("sidebar.choose_directory")).set_can_create_directories(true);
        if let Some(dir) = self.active_cwd() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.open(ctx, Some(dir), true);
        }
    }

    fn active_cwd(&self) -> Option<PathBuf> {
        let session = self.sessions.get(&self.model.active_term()?)?;
        process::cwd(session.foreground_pid()?)
    }

    fn close(&mut self, id: TermId) {
        self.model.close(id);
        self.sessions.remove(&id);
        self.views.remove(&id);
    }

    /// Closes a pane, or a workspace with all its panes. Asks for a second try while Claude Code runs in it.
    fn request_close(&mut self, target: Target) {
        let panes: Vec<_> = match target {
            Target::Pane(id) => self.model.pane_mut(id).map(|p| (p.id, p.agent)).into_iter().collect(),
            Target::Workspace(id) => {
                let ws = self.model.workspaces.iter().find(|w| w.id == id);
                ws.into_iter().flat_map(|w| &w.panes).map(|p| (p.id, p.agent)).collect()
            }
        };
        if panes.iter().any(|p| p.1) && !self.is_close_armed(target) {
            self.close_armed = Some((target, Instant::now()));
            return;
        }
        for (id, _) in panes {
            self.close(id);
        }
    }

    fn is_close_armed(&self, target: Target) -> bool {
        self.close_armed.is_some_and(|(t, at)| t == target && at.elapsed() < Duration::from_secs(3))
    }

    fn start_rename(&mut self, target: Target) {
        let text = match target {
            Target::Workspace(id) => self.model.workspaces.iter().find(|w| w.id == id).map(|w| w.label().to_owned()),
            Target::Pane(id) => self.model.pane_mut(id).map(|t| t.agent_label().to_owned()),
        };
        self.rename = text.map(|text| Rename { target, text, started: false });
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok((id, event)) = self.rx.try_recv() {
            match event {
                TermEvent::Title(title) => {
                    if let Some(pane) = self.model.pane_mut(id) {
                        pane.title = title;
                    }
                }
                TermEvent::ResetTitle => {
                    if let Some(pane) = self.model.pane_mut(id) {
                        pane.title.clear();
                    }
                }
                TermEvent::ClipboardStore(_, text) => ctx.copy_text(text),
                TermEvent::ColorRequest(index, format) => {
                    if let Some(s) = self.sessions.get(&id) {
                        let c = view::indexed(index, s.term.lock().colors(), &self.style.colors);
                        s.write(format(Rgb { r: c.r(), g: c.g(), b: c.b() }).into_bytes());
                    }
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    if let Some(s) = self.sessions.get(&id) {
                        s.write(format(s.size.into()).into_bytes());
                    }
                }
                TermEvent::Exit | TermEvent::ChildExit(_) => self.close(id),
                _ => {}
            }
        }
    }

    /// Checks foreground processes to track Claude Code starting and stopping, and to update workspace names.
    fn poll_processes(&mut self) {
        for (&id, session) in &self.sessions {
            let Some(pid) = session.foreground_pid() else { continue };
            // This fails for root processes and during process switches. Keep the previous state.
            let Some(argv) = process::argv(pid) else { continue };
            let cwd = process::cwd(pid);
            let name = cwd.as_deref().map(process::auto_name);
            let agent = process::is_claude(&argv);
            self.model.set_agent(id, agent, name.as_deref().unwrap_or("workspace"));
            if let Some(pane) = self.model.pane_mut(id) {
                let claude = self.paths.claude.as_deref().filter(|_| agent);
                let session = claude.and_then(|dir| process::session_in(dir, pid));
                pane.status = session.as_ref().and_then(|s| s.1);
                pane.set_session(session.map(|s| s.0));
            }
            if let Some(name) = name {
                self.model.set_auto_name(id, name);
            }
            if let (Some(pane), Some(_)) = (self.model.pane_mut(id), &cwd) {
                pane.cwd = cwd;
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let shift = cmd | Modifiers::SHIFT;
        let hit = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));

        // consume_shortcut ignores extra Shift, so check the shortcuts with Shift first.
        if hit(shift, Key::R) {
            if let Some(pane) = self.model.active_pane().filter(|t| t.agent) {
                self.start_rename(Target::Pane(pane.id));
            }
        } else if hit(cmd, Key::R)
            && let Some(ws) = self.model.workspaces.get(self.model.active)
        {
            self.start_rename(Target::Workspace(ws.id));
        }
        if hit(shift, Key::CloseBracket) || hit(shift, Key::CloseCurlyBracket) {
            self.model.cycle(1);
        }
        if hit(shift, Key::OpenBracket) || hit(shift, Key::OpenCurlyBracket) {
            self.model.cycle(-1);
        }
        let option = cmd | Modifiers::ALT;
        if hit(cmd, Key::CloseBracket) || hit(option, Key::ArrowRight) {
            self.model.cycle_pane(1);
        }
        if hit(cmd, Key::OpenBracket) || hit(option, Key::ArrowLeft) {
            self.model.cycle_pane(-1);
        }
        if hit(cmd, Key::T) {
            self.open(ctx, self.active_cwd(), true);
        }
        if hit(cmd, Key::O) {
            self.open_directory(ctx);
        }
        if hit(cmd, Key::D) {
            self.open(ctx, self.active_cwd(), false);
        }
        if hit(cmd, Key::W)
            && let Some(id) = self.model.active_term()
        {
            self.request_close(Target::Pane(id));
        }
        if hit(cmd, Key::Plus) || hit(cmd, Key::Equals) {
            self.zoom_by(1.0);
        }
        if hit(cmd, Key::Minus) {
            self.zoom_by(-1.0);
        }
        if hit(cmd, Key::Num0) {
            self.zoom = 0.0;
        }
        if hit(cmd, Key::Comma) {
            if self.settings.is_some() {
                ctx.send_viewport_cmd_to(settings_id(), egui::ViewportCommand::Focus);
            } else {
                self.settings = Some(Settings::new());
            }
        }
        let digits =
            [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (i, key) in digits.into_iter().enumerate() {
            if hit(cmd, key) {
                self.model.select(i);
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
                match target {
                    Target::Workspace(id) => self.model.rename_workspace(id, &rename.text),
                    Target::Pane(id) => self.model.rename_agent(id, &rename.text),
                }
            }
        }
        true
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("sidebar.workspaces")).color(self.style.colors.muted).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("+").on_hover_text(t!("sidebar.new_terminal")).clicked() {
                    self.open(ui.ctx(), self.active_cwd(), true);
                }
                if ui.small_button("📂").on_hover_text(t!("sidebar.open_directory")).clicked() {
                    self.open_directory(ui.ctx());
                }
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, ws) in self.model.workspaces.clone().into_iter().enumerate() {
                let target = Target::Workspace(ws.id);
                if self.rename_field(ui, target) {
                    self.workspace_agents(ui, &ws);
                    continue;
                }
                let name = RichText::new(ws.label()).strong();
                let r = row(ui, i == self.model.active, None, name, None);
                let close = self.close_button(ui, r.rect, target);
                let r = r.on_hover_text(t!("sidebar.rename_workspace"));
                if close {
                    self.request_close(target);
                    // The rows below have moved.
                    break;
                }
                if r.clicked() {
                    self.model.select(i);
                }
                if r.double_clicked() {
                    self.start_rename(target);
                }
                self.workspace_agents(ui, &ws);
            }
            self.agents(ui);
        });
    }

    /// Lists what runs in a workspace, below its row. The details are in the list of agents.
    fn workspace_agents(&mut self, ui: &mut Ui, ws: &Workspace) {
        for pane in ws.panes.iter().filter(|p| p.agent) {
            let (dot, status) = status_look(pane.status, &self.style.colors);
            let text =
                [pane.agent_label(), status].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let name = RichText::new(text).small().color(self.style.colors.muted);
            let r = ui.horizontal(|ui| {
                ui.add_space(8.0);
                row(ui, false, Some(dot), name, None)
            });
            if r.inner.clicked() {
                self.model.focus(pane.id);
            }
        }
    }

    /// Lists every running Claude Code, whatever its workspace.
    fn agents(&mut self, ui: &mut Ui) {
        let agents: Vec<_> = self.model.agents().map(|(ws, pane)| (ws.label().to_owned(), pane.clone())).collect();
        if agents.is_empty() {
            return;
        }
        ui.add_space(14.0);
        ui.label(RichText::new(t!("sidebar.agents")).color(self.style.colors.muted).small());
        ui.add_space(4.0);
        let active = self.model.active_term();
        for (workspace, pane) in agents {
            let target = Target::Pane(pane.id);
            if self.rename_field(ui, target) {
                continue;
            }
            let colors = &self.style.colors;
            let (dot, status) = status_look(pane.status, colors);
            let detail = [status, &pane.title].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let name = RichText::new(pane.agent_name.unwrap_or(workspace));
            let r = row(ui, active == Some(pane.id), Some(dot), name, Some((&detail, colors.muted)))
                .on_hover_text(t!("sidebar.rename_agent"));
            if r.clicked() {
                self.model.focus(pane.id);
            }
            if r.double_clicked() {
                self.start_rename(target);
            }
        }
    }

    /// Shows × at the right end of a row under the pointer, and returns true when it is clicked.
    fn close_button(&self, ui: &mut Ui, row: egui::Rect, target: Target) -> bool {
        let armed = self.is_close_armed(target);
        if !armed && !ui.rect_contains_pointer(row) {
            return false;
        }
        let rect = egui::Rect::from_center_size(row.right_center() - vec2(12.0, 0.0), egui::Vec2::splat(16.0));
        let response = ui.interact(rect, ui.scope_id().with(("close", target)), Sense::click());
        let colors = &self.style.colors;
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

    /// Paints the title bar behind the window buttons and shows the workspace name in it.
    fn handle_updates(&mut self) {
        let Some(updater) = &self.updater else { return };
        while let Ok(event) = updater.events.try_recv() {
            self.update = match event {
                update::Event::Checking => UpdateState::Checking,
                update::Event::UpToDate => UpdateState::UpToDate(Instant::now()),
                update::Event::Downloading(version) => UpdateState::Downloading(version),
                update::Event::Ready(update) => UpdateState::Ready(update),
                update::Event::CheckFailed(e) => {
                    // Being offline is normal, so report it only if the user asked.
                    if self.check_requested {
                        self.error = Some(t!("error.update_check", error = e));
                    }
                    UpdateState::Idle
                }
                update::Event::DownloadFailed(e) => {
                    self.error = Some(t!("error.update", error = e));
                    UpdateState::Idle
                }
            };
            self.check_requested &= matches!(self.update, UpdateState::Checking);
        }
    }

    fn update_button(&mut self, ui: &mut Ui) {
        const SHOWN: Duration = Duration::from_secs(5);
        let Some(updater) = &self.updater else { return };
        let armed = self.update_armed.is_some_and(|at| at.elapsed() < SHOWN);
        let status = match &self.update {
            UpdateState::Checking => Some(t!("update.checking").to_owned()),
            UpdateState::UpToDate(at) if at.elapsed() < SHOWN => Some(t!("update.up_to_date").to_owned()),
            UpdateState::Downloading(version) => Some(t!("update.downloading", version = version)),
            _ => None,
        };
        let colors = &self.style.colors;
        if let Some(status) = status {
            ui.label(RichText::new(status).size(11.5).color(colors.muted));
            return;
        }
        let ready = matches!(self.update, UpdateState::Ready(_));
        let (label, hint) = match &self.update {
            UpdateState::Ready(_) if armed => (t!("update.confirm"), t!("update.confirm_hint").to_owned()),
            UpdateState::Ready(update) => (t!("update.button"), t!("update.install", version = update.version)),
            _ => (t!("update.button"), t!("update.check", version = env!("CARGO_PKG_VERSION"))),
        };
        ui.spacing_mut().button_padding = vec2(9.0, 0.0);
        ui.spacing_mut().interact_size.y = 18.0;
        let button = egui::Button::new(RichText::new(label).size(11.5).color(colors.accent))
            .fill(colors.accent.gamma_multiply(0.15))
            .corner_radius(9.0);
        let response = ui.add(button).on_hover_text(hint);
        if ready {
            // A notification dot, with a gap around it to stand out from the button.
            let center = response.rect.right_top() + vec2(-2.0, 2.0);
            ui.painter().circle_filled(center, 5.0, colors.sidebar);
            ui.painter().circle_filled(center, 3.5, colors.ansi[1]);
        }
        if !response.clicked() {
            return;
        }
        let running = self.model.workspaces.iter().flat_map(|w| &w.panes).any(|t| t.agent);
        if !ready {
            self.check_requested = true;
            updater.check();
        } else if running && !armed {
            self.update_armed = Some(Instant::now());
        } else {
            self.relaunch = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn notices(&mut self, ui: &mut Ui) {
        if let Some((target, _)) = self.close_armed {
            let exists = match target {
                Target::Pane(id) => self.sessions.contains_key(&id),
                Target::Workspace(id) => self.model.workspaces.iter().any(|w| w.id == id),
            };
            if exists && self.is_close_armed(target) {
                let text = match target {
                    Target::Pane(_) => t!("notice.close_running"),
                    Target::Workspace(_) => t!("notice.close_workspace"),
                };
                ui.colored_label(self.style.colors.accent, text);
            } else {
                self.close_armed = None;
            }
        }
        // The button is in the title bar, which full screen hides.
        if matches!(self.update, UpdateState::Ready(_)) && ui.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            self.update_button(ui);
        }
        if let Some(error) = &self.config_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(error) = &self.error {
            let dismissed = ui.colored_label(ui.visuals().error_fg_color, error).interact(Sense::click()).clicked();
            if dismissed {
                self.error = None;
            }
        }
    }

    /// Draws the panes of the current workspace side by side.
    fn panes(&mut self, ui: &mut Ui, focused: bool) {
        const DIVIDER: f32 = 5.0;
        const MIN_WIDTH: f32 = 60.0;
        let font_size = self.font_size();
        let Some(ws) = self.model.workspaces.get_mut(self.model.active) else { return };
        let area = ui.available_rect_before_wrap();
        let count = ws.panes.len();
        let total: f32 = ws.panes.iter().map(|p| p.width).sum();
        let scale = (area.width() - DIVIDER * (count - 1) as f32).max(1.0) / total;

        let mut left = area.left();
        let mut rects = Vec::new();
        for pane in &ws.panes {
            let size = vec2(pane.width * scale, area.height());
            rects.push(egui::Rect::from_min_size(egui::pos2(left, area.top()), size));
            left += size.x + DIVIDER;
        }
        if ui.input(|i| i.pointer.primary_pressed())
            && let Some(clicked) = rects.iter().position(|&r| ui.rect_contains_pointer(r))
        {
            ws.active = clicked;
        }
        for (i, (pane, &rect)) in ws.panes.iter().zip(&rects).enumerate() {
            let active = i == ws.active;
            if let (Some(session), Some(view)) = (self.sessions.get_mut(&pane.id), self.views.get_mut(&pane.id)) {
                ui.scope_builder(egui::UiBuilder::new().id_salt(pane.id).max_rect(rect), |ui| {
                    view.show(ui, session, &self.style, font_size, focused && active);
                });
            }
            if active && count > 1 {
                ui.painter().hline(rect.x_range(), rect.top() + 0.5, egui::Stroke::new(1.0, self.style.colors.accent));
            }
        }

        for i in 1..count {
            let gap = egui::Rect::from_x_y_ranges(rects[i - 1].right()..=rects[i].left(), area.y_range());
            let response = ui.interact(gap, ui.scope_id().with(("divider", ws.panes[i].id)), Sense::click_and_drag());
            let response = response.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
            let colors = &self.style.colors;
            let strength = if response.hovered() || response.dragged() { 0.4 } else { 0.15 };
            let color = colors.background.lerp_to_gamma(colors.foreground, strength);
            ui.painter().vline(gap.center().x, gap.y_range(), egui::Stroke::new(1.0, color));
            if response.double_clicked() {
                ws.panes.iter_mut().for_each(|p| p.width = 1.0);
                break;
            }
            let both = ws.panes[i - 1].width + ws.panes[i].width;
            let min = (MIN_WIDTH / scale).min(both / 2.0);
            if response.dragged() {
                let width = ws.panes[i - 1].width + response.drag_delta().x / scale;
                ws.panes[i - 1].width = width.clamp(min, both - min);
                ws.panes[i].width = both - ws.panes[i - 1].width;
            }
        }
    }
}

/// Where the first workspace opens when there is nothing to restore: `~/.cabostty/ws`, created if missing.
fn first_dir(home: &Path) -> PathBuf {
    let dir = home.join(".cabostty/ws");
    if std::fs::create_dir_all(&dir).is_ok() { dir } else { home.to_owned() }
}

/// Dot color and text for what an agent is doing.
fn status_look(status: Option<Status>, colors: &style::Colors) -> (Color32, &'static str) {
    match status {
        Some(Status::Working) => (colors.ansi[4], t!("agent.working")),
        Some(Status::Waiting) => (colors.accent, t!("agent.waiting")),
        Some(Status::Idle) => (colors.ansi[2], t!("agent.idle")),
        None => (colors.muted, ""),
    }
}

/// One sidebar row, with a colored dot before the name if given. Long text is truncated.
fn row(
    ui: &mut Ui,
    active: bool,
    dot: Option<Color32>,
    name: RichText,
    detail: Option<(&str, Color32)>,
) -> egui::Response {
    let detail = detail.filter(|(d, _)| !d.is_empty());
    let height = if detail.is_some() { 36.0 } else { 22.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if active || response.hovered() {
        let alpha = if active { 28 } else { 12 };
        ui.painter().rect_filled(rect, 4.0, ui.visuals().text_color().gamma_multiply_u8(alpha));
    }
    let mut inner = rect.shrink2(vec2(6.0, 2.0));
    if let Some(color) = dot {
        ui.painter().circle_filled(inner.left_top() + vec2(4.0, 9.0), 3.5, color);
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

/// The parts of a frame, without `eframe::Frame` so that tests can call them.
impl App {
    /// Handles events, polling and shortcuts, before drawing.
    fn step(&mut self, ctx: &egui::Context) {
        self.drain_events(ctx);
        self.handle_updates();
        if self.last_poll.elapsed() >= POLL {
            self.last_poll = Instant::now();
            self.reload_config(ctx);
            self.poll_processes();
            self.save();
        }
        ctx.request_repaint_after(POLL);
        if self.rename.is_none() {
            self.shortcuts(ctx);
        }
        if self.model.workspaces.is_empty() && self.error.is_none() {
            self.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Draws the window.
    fn show(&mut self, ui: &mut Ui) {
        // Decide this before the sidebar, so the Enter that confirms a name
        // does not reach the terminal in the same frame.
        let focused = self.rename.is_none();
        let title = self.model.workspaces.get(self.model.active).map_or_else(String::new, |ws| ws.label().to_owned());
        let fill = ui.visuals().panel_fill;
        view::title_bar(ui, &title, fill, self.style.colors.muted, |ui| self.update_button(ui));
        self.settings_window(&ui.ctx().clone());
        // When the configured width changes, forget the width set by dragging.
        let width = self.style.layout.sidebar_width;
        egui::Panel::left(egui::Id::unique(("sidebar", width.to_bits())))
            .default_size(width)
            .show(ui, |ui| self.sidebar(ui));
        let colors = &self.style.colors;
        let fill = colors.background.gamma_multiply(colors.background_opacity);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
            self.notices(ui);
            self.panes(ui, focused);
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Only the panels paint a background, so that what is behind the window shows through.
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.step(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self) {
        if self.unsaved_style {
            self.save_style();
        }
        self.poll_processes();
        self.save();
        if let UpdateState::Ready(update) = &self.update {
            if let Err(e) = update.install() {
                eprintln!("update failed: {e}");
            }
            if self.relaunch
                && let Err(e) = update.relaunch_after_exit()
            {
                eprintln!("relaunch failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the app without a window, on a temporary home directory.
    #[test]
    fn starts_with_one_workspace() {
        let home = std::env::temp_dir().join(format!("cabostty-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".config/cabostty")).unwrap();
        std::fs::write(home.join(".config/cabostty/config.toml"), "[font]\nsize = 20").unwrap();

        let ctx = egui::Context::default();
        let paths = Paths { home: Some(home.clone()), claude: Some(home.join(".claude")) };
        let mut app = App::start(&ctx, paths);
        assert_eq!(app.model.workspaces.len(), 1);
        assert_eq!(app.model.active_pane().unwrap().cwd, Some(home.join(".cabostty/ws")));
        assert_eq!(app.style.font.size, 20.0, "the configuration must come from the given home");

        // Make the first frame poll, which also saves the state.
        app.last_poll -= POLL;
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1100.0, 700.0)));
        let raw = egui::RawInput { screen_rect, ..Default::default() };
        let mut output = ctx.run_ui(raw, |ui| {
            app.step(ui.ctx());
            app.show(ui);
        });
        output.textures_delta.clear();

        assert_eq!(app.model.workspaces.len(), 1);
        assert_eq!((&app.error, &app.config_error), (&None, &None));
        assert!(home.join("Library/Application Support/cabostty/state.json").is_file());
        drop(app);
        std::fs::remove_dir_all(home).unwrap();
    }
}
