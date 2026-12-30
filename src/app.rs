//! The whole window: sidebar, tabs and shortcuts.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::vte::ansi::Rgb;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, RichText, Sense, Ui, vec2};

use crate::model::{Model, TermId, WsId};
use crate::process;
use crate::session::{Session, Size};
use crate::settings::Settings;
use crate::state::{State, Store};
use crate::style::{self, Style};
use crate::update::{self, Update};
use crate::view::{self, TermView};

const POLL: Duration = Duration::from_millis(700);
/// Height of the macOS title bar.
const TITLE_BAR: f32 = 28.0;

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Workspace(WsId),
    Agent(TermId),
}

struct Rename {
    target: Target,
    text: String,
    started: bool,
}

pub struct App {
    model: Model,
    sessions: HashMap<TermId, Session>,
    views: HashMap<TermId, TermView>,
    next_id: TermId,
    tx: mpsc::Sender<(TermId, TermEvent)>,
    rx: mpsc::Receiver<(TermId, TermEvent)>,
    last_poll: Instant,
    rename: Option<Rename>,
    /// Terminal the user tried to close while its agent was running, and when. A second try closes it.
    close_armed: Option<(TermId, Instant)>,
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
    /// None if another wsterm is using the state; then nothing is restored or saved.
    store: Option<Store>,
    update_rx: Option<mpsc::Receiver<Result<Update, String>>>,
    update: Option<Update>,
    relaunch: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Use Cmd +/- for the terminal font size, not to zoom the whole window.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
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
            update_rx: None,
            update: None,
            relaunch: false,
        };
        app.apply_style(&cc.egui_ctx, Style::default(), true);
        app.reload_config(&cc.egui_ctx);
        app.restore(&cc.egui_ctx);
        // Only the instance that owns the state updates, so that two never replace the app at once.
        if app.style.update.auto && app.store.is_some() {
            let wake = cc.egui_ctx.clone();
            app.update_rx = update::start(move || wake.request_repaint());
        }
        if !app.model.workspaces.is_empty() {
            return app;
        }
        app.open(&cc.egui_ctx, first_dir(), true);
        app
    }

    /// Applies the configuration file if it changed. Keeps the current style if it has a mistake.
    fn reload_config(&mut self, ctx: &egui::Context) {
        if self.unsaved_style {
            return;
        }
        let text = match style::read() {
            Ok(text) => text,
            Err(e) => {
                self.config_error = Some(format!("設定ファイルを読めません: {e}"));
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
            Err(e) => self.config_error = Some(format!("設定ファイルに誤りがあります: {e}")),
        }
        self.config = Some(text);
    }

    fn apply_style(&mut self, ctx: &egui::Context, style: Style, load_fonts: bool) {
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

    fn settings_panel(&mut self, ui: &mut Ui) {
        let Some(settings) = &mut self.settings else { return };
        let ctx = &ui.ctx().clone();
        let mut style = self.style.clone();
        let response = settings.show(ui, &mut style, self.config_valid);
        if response.changed {
            let font_changed = style.font.family != self.style.font.family;
            self.apply_style(ctx, style, font_changed);
            self.unsaved_style = true;
        }
        if response.close {
            self.settings = None;
        }
        // Save once a slider or color is released, not on every step of the drag.
        if self.unsaved_style && !ctx.input(|i| i.pointer.any_down()) {
            self.save_style();
        }
        if response.open_file
            && let Err(e) = style::open_in_editor()
        {
            self.error = Some(format!("設定ファイルを開けませんでした: {e}"));
        }
    }

    fn save_style(&mut self) {
        self.unsaved_style = false;
        match style::write(&self.style) {
            Ok(text) => self.config = Some(text),
            Err(e) => self.error = Some(format!("設定を保存できませんでした: {e}")),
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
        let state = match Store::default_dir().map(|dir| Store::open(&dir)) {
            Some(Ok(Some(store))) => self.store.insert(store).load(),
            Some(Err(e)) => Err(e),
            Some(Ok(None)) | None => return,
        };
        let state = state.unwrap_or_else(|e| {
            self.error = Some(format!("前回の Workspace を復元できませんでした: {e}"));
            State::default()
        });
        self.zoom = state.zoom;
        let mut active = None;
        for (i, saved) in state.workspaces.into_iter().enumerate() {
            let mut opened = Vec::new();
            for tab in saved.tabs {
                let exists = tab.cwd.as_ref().is_some_and(|d| d.is_dir());
                // If the directory is gone, use its closest remaining parent.
                let cwd = tab.cwd.and_then(|d| d.ancestors().find(|p| p.is_dir()).map(PathBuf::from));
                if let Some(id) = self.open(ctx, cwd, opened.is_empty()) {
                    self.model.rename_agent(id, tab.agent_name.as_deref().unwrap_or_default());
                    opened.push(id);
                    // Claude Code finds a session only from the directory it belongs to.
                    if self.style.claude.resume && exists {
                        self.resume(id, tab.session);
                    }
                }
            }
            let Some(&id) = opened.get(saved.active).or(opened.last()) else { continue };
            self.model.focus(id);
            let ws = &mut self.model.workspaces[self.model.active];
            ws.name = saved.name;
            if let Some(dir) = &ws.tabs[ws.active].cwd {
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
        let Some(command) = session.as_deref().and_then(process::resume_command) else { return };
        if let (Some(tab), Some(s)) = (self.model.tab_mut(id), self.sessions.get(&id)) {
            s.write(format!("{command}\r").into_bytes());
            tab.session = session;
            tab.resuming = Some(Instant::now());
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
            self.error = Some(format!("Workspace を保存できませんでした: {e}"));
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
                    self.model.open_in_active(id);
                }
                if let Some(tab) = self.model.tab_mut(id) {
                    tab.cwd = cwd;
                }
                Some(id)
            }
            Err(e) => {
                self.error = Some(format!("シェルを起動できませんでした: {e}"));
                None
            }
        }
    }

    /// Lets the user choose a directory and opens it in a new workspace. Blocks until the dialog closes.
    fn open_directory(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().set_title("ディレクトリを開く").set_can_create_directories(true);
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

    fn request_close(&mut self, id: TermId) {
        let running = self.model.tab_mut(id).is_some_and(|t| t.agent);
        let confirmed = self.close_armed.is_some_and(|(t, at)| t == id && at.elapsed() < Duration::from_secs(3));
        if running && !confirmed {
            self.close_armed = Some((id, Instant::now()));
        } else {
            self.close(id);
        }
    }

    fn start_rename(&mut self, target: Target) {
        let text = match target {
            Target::Workspace(id) => self.model.workspaces.iter().find(|w| w.id == id).map(|w| w.label().to_owned()),
            Target::Agent(id) => self.model.tab_mut(id).map(|t| t.agent_label().to_owned()),
        };
        self.rename = text.map(|text| Rename { target, text, started: false });
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok((id, event)) = self.rx.try_recv() {
            match event {
                TermEvent::Title(title) => {
                    if let Some(tab) = self.model.tab_mut(id) {
                        tab.title = title;
                    }
                }
                TermEvent::ResetTitle => {
                    if let Some(tab) = self.model.tab_mut(id) {
                        tab.title.clear();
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
            if let Some(tab) = self.model.tab_mut(id) {
                tab.set_session(if agent { process::claude_session(pid) } else { None });
            }
            if let Some(name) = name {
                self.model.set_auto_name(id, name);
            }
            if let (Some(tab), Some(_)) = (self.model.tab_mut(id), &cwd) {
                tab.cwd = cwd;
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let shift = cmd | Modifiers::SHIFT;
        let hit = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));

        if self.settings.is_some() {
            // Other shortcuts would act on the terminal behind the window.
            if hit(cmd, Key::Comma) || hit(cmd, Key::W) || hit(Modifiers::NONE, Key::Escape) {
                self.settings = None;
            }
            return;
        }
        // consume_shortcut ignores extra Shift, so check the shortcuts with Shift first.
        if hit(shift, Key::R) {
            if let Some(tab) = self.model.active_tab().filter(|t| t.agent) {
                self.start_rename(Target::Agent(tab.id));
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
            self.request_close(id);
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
            self.settings = Some(Settings::new());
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
                    Target::Agent(id) => self.model.rename_agent(id, &rename.text),
                }
            }
        }
        true
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Workspaces").color(self.style.colors.muted).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("+").on_hover_text("新規ターミナル (⌘T)").clicked() {
                    self.open(ui.ctx(), self.active_cwd(), true);
                }
                if ui.small_button("📂").on_hover_text("ディレクトリを選んで開く (⌘O)").clicked() {
                    self.open_directory(ui.ctx());
                }
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, ws) in self.model.workspaces.clone().into_iter().enumerate() {
                let active = i == self.model.active;
                let target = Target::Workspace(ws.id);
                if !self.rename_field(ui, target) {
                    let r = row(ui, active, 0.0, RichText::new(ws.label()).strong(), None)
                        .on_hover_text("ダブルクリックで名前を変更 (⌘R)");
                    if r.clicked() {
                        self.model.select(i);
                    }
                    if r.double_clicked() {
                        self.start_rename(target);
                    }
                }
                for tab in ws.tabs.iter().filter(|t| t.agent) {
                    let target = Target::Agent(tab.id);
                    if self.rename_field(ui, target) {
                        continue;
                    }
                    let name = RichText::new(format!("● {}", tab.agent_label())).color(self.style.colors.accent);
                    let r = row(ui, false, 12.0, name, Some((&tab.title, self.style.colors.muted)))
                        .on_hover_text("ダブルクリックで名前を変更 (⇧⌘R)");
                    if r.clicked() {
                        self.model.focus(tab.id);
                    }
                    if r.double_clicked() {
                        self.start_rename(target);
                    }
                }
                ui.add_space(4.0);
            }
        });
    }

    /// Paints the title bar behind the window buttons and shows the workspace name in it.
    fn title_bar(&self, ui: &mut Ui) {
        if ui.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let frame = egui::Frame::new().fill(ui.visuals().panel_fill);
        egui::Panel::top("title_bar").exact_size(TITLE_BAR).frame(frame).show_separator_line(false).show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            if response.double_clicked() {
                let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            } else if response.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if let Some(ws) = self.model.workspaces.get(self.model.active) {
                // Leave room for the window buttons on both sides to keep the name centered.
                let font = egui::FontId::new(13.0, egui::FontFamily::Name(view::UI_BOLD.into()));
                let title = RichText::new(ws.label()).font(font).color(self.style.colors.muted);
                ui.put(rect.shrink2(vec2(80.0, 0.0)), egui::Label::new(title).truncate().selectable(false));
            }
        });
    }

    fn notices(&mut self, ui: &mut Ui) {
        if let Some((id, at)) = self.close_armed {
            if at.elapsed() < Duration::from_secs(3) && self.sessions.contains_key(&id) {
                ui.colored_label(
                    self.style.colors.accent,
                    "Claude Code が実行中です。閉じるにはもう一度 ⌘W を押してください。",
                );
            } else {
                self.close_armed = None;
            }
        }
        if let Some(update) = &self.update {
            ui.horizontal(|ui| {
                let running = self.model.workspaces.iter().flat_map(|w| &w.tabs).any(|t| t.agent);
                ui.colored_label(
                    self.style.colors.accent,
                    format!("wsterm {} をダウンロードしました。終了時に更新します。", update.version),
                );
                let label =
                    if running { "Claude Code を終了して今すぐ更新" } else { "再起動して更新" };
                if ui.small_button(label).clicked() {
                    self.relaunch = true;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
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

    fn tabs(&mut self, ui: &mut Ui) {
        let Some(ws) = self.model.workspaces.get(self.model.active) else { return };
        if ws.tabs.len() < 2 {
            return;
        }
        let mut chosen = None;
        ui.horizontal(|ui| {
            for (i, tab) in ws.tabs.iter().enumerate() {
                let label: String = tab.tab_label().chars().take(24).collect();
                if ui.selectable_label(i == ws.active, label).clicked() {
                    chosen = Some(tab.id);
                }
            }
        });
        if let Some(id) = chosen {
            self.model.focus(id);
        }
    }
}

/// Where the first workspace opens when there is nothing to restore: `~/.wsterm/ws`, created if missing.
fn first_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let dir = home.join(".wsterm/ws");
    Some(if std::fs::create_dir_all(&dir).is_ok() { dir } else { home })
}

/// One sidebar row. Long text is truncated.
fn row(ui: &mut Ui, active: bool, indent: f32, name: RichText, detail: Option<(&str, Color32)>) -> egui::Response {
    let detail = detail.filter(|(d, _)| !d.is_empty());
    let height = if detail.is_some() { 36.0 } else { 22.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if active || response.hovered() {
        let alpha = if active { 28 } else { 12 };
        ui.painter().rect_filled(rect, 4.0, ui.visuals().text_color().gamma_multiply_u8(alpha));
    }
    let mut inner = rect.shrink2(vec2(6.0, 2.0));
    inner.min.x += indent;
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(egui::Label::new(name).truncate().selectable(false));
        if let Some((detail, muted)) = detail {
            ui.add(egui::Label::new(RichText::new(detail).small().color(muted)).truncate().selectable(false));
        }
    });
    response
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Only the panels paint a background, so that what is behind the window shows through.
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        match self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            Some(Ok(update)) => self.update = Some(update),
            Some(Err(e)) => self.error = Some(format!("更新できませんでした: {e}")),
            None => {}
        }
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

    fn on_exit(&mut self) {
        if self.unsaved_style {
            self.save_style();
        }
        self.poll_processes();
        self.save();
        if let Some(update) = self.update.take() {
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

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        // Decide this before the sidebar, so the Enter that confirms a name
        // does not reach the terminal in the same frame.
        let focused = self.rename.is_none() && self.settings.is_none();
        self.title_bar(ui);
        self.settings_panel(ui);
        // When the configured width changes, forget the width set by dragging.
        let width = self.style.layout.sidebar_width;
        egui::Panel::left(egui::Id::unique(("sidebar", width.to_bits())))
            .default_size(width)
            .show(ui, |ui| self.sidebar(ui));
        let colors = &self.style.colors;
        let fill = colors.background.gamma_multiply(colors.background_opacity);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
            self.notices(ui);
            self.tabs(ui);
            let Some(id) = self.model.active_term() else { return };
            let font_size = self.font_size();
            if let (Some(session), Some(view)) = (self.sessions.get_mut(&id), self.views.get_mut(&id)) {
                view.show(ui, session, &self.style, font_size, focused);
            }
        });
    }
}
