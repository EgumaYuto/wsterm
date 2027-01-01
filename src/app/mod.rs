//! The whole window: puts its parts together, and runs the commands.

#[cfg(test)]
mod clips;
pub mod command;
mod config;
mod restore;
mod updates;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::vte::ansi::Rgb;
use eframe::egui::{self, Ui};

use self::command::{Command, Destination, Target};
use self::config::Config;
use self::restore::{Storage, workspace_dir};
use self::updates::Updates;
use crate::i18n::t;
use crate::model::{Model, TermId};
use crate::notify::{Agent, Center, Notifications};
use crate::process::{self, ClaudeSession};
use crate::style::{self, NewTabDirectory};
use crate::terminal::colors;
use crate::terminal::fonts::BOLD;
use crate::terminal::session::{Session, Size};
use crate::terminal::view::TermView;
use crate::ui::directory_menu::{self, DirectoryMenu};
use crate::ui::notices::Notices;
use crate::ui::panes::Panes;
use crate::ui::sidebar::{Rename, Sidebar};
use crate::ui::tab_bar::TabBar;
use crate::ui::title_bar::{title_bar, update_button};
use crate::update::Updater;

const POLL: Duration = Duration::from_millis(700);
/// How often to check whether a shell is ready for the command that waits for it.
const SHELL_POLL: Duration = Duration::from_millis(20);

/// How long to wait for disks to tell whether directories exist. Then those on a disk that hangs count as missing.
const DIRECTORY_CHECK: Duration = Duration::from_millis(300);

/// Files and directories outside the app that it uses. Tests use their own.
struct Paths {
    /// Holds the configuration, the saved state and the workspace directory. None if `HOME` is not set.
    home: Option<PathBuf>,
    claude: Option<PathBuf>,
    /// Program to run in the terminals. None for the login shell of the user.
    shell: Option<PathBuf>,
}

pub struct App {
    paths: Paths,
    model: Model,
    sessions: HashMap<TermId, Session>,
    views: HashMap<TermId, TermView>,
    next_id: TermId,
    /// A shell has started since launch. Without one, having no tabs does not mean that the user closed them.
    opened: bool,
    tx: mpsc::Sender<(TermId, TermEvent)>,
    rx: mpsc::Receiver<(TermId, TermEvent)>,
    last_poll: Instant,
    /// State of the sidebar. While set, the terminal has no focus and the shortcuts are off.
    rename: Option<Rename>,
    /// The last chosen directories, while they show. They get all key input then.
    directory_menu: Option<DirectoryMenu>,
    /// Lets the user choose a directory, starting in the given one. Blocks until then. Tests use their own.
    directory_dialog: Box<dyn Fn(Option<PathBuf>) -> Option<PathBuf>>,
    /// Terminal the user tried to close while its agent was running, and when. A second try closes it.
    close_armed: Option<(Target, Instant)>,
    error: Option<String>,
    config: Config,
    /// Offset from the configured font size (⌘+ / ⌘-).
    zoom: f32,
    storage: Storage,
    updates: Updates,
    notifications: Notifications,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut app = Self::start(&cc.egui_ctx, Paths { home, claude: process::claude_dir(), shell: None });
        let wake = cc.egui_ctx.clone();
        app.notifications = Notifications::new(Center::new(move || wake.request_repaint()));
        app
    }

    /// Needs no window, so that tests can call it.
    fn start(ctx: &egui::Context, paths: Paths) -> Self {
        // Use Cmd +/- for the terminal font size, not to zoom the whole window.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (tx, rx) = mpsc::channel();
        let config = Config::new(ctx, paths.home.as_deref());
        let mut app = Self {
            paths,
            model: Model::default(),
            sessions: HashMap::new(),
            views: HashMap::new(),
            next_id: 0,
            opened: false,
            tx,
            rx,
            last_poll: Instant::now(),
            rename: None,
            directory_menu: None,
            directory_dialog: Box::new(directory_dialog),
            close_armed: None,
            error: None,
            config,
            zoom: 0.0,
            storage: Storage::default(),
            updates: Updates::new(None),
            notifications: Notifications::new(None),
        };
        app.restore(ctx);
        // Only the instance that owns the state updates, so that two never replace the app at once.
        if app.storage.owned() {
            let wake = ctx.clone();
            app.updates = Updates::new(Updater::start(app.config.style.update.auto, move || wake.request_repaint()));
        }
        if !app.model.tabs.is_empty() {
            return app;
        }
        app.open_tab(ctx, app.new_tab_dir(), Destination::In(None));
        app
    }

    fn font_size(&self) -> f32 {
        (self.config.style.font.size + self.zoom).clamp(*style::FONT_SIZE.start(), *style::FONT_SIZE.end())
    }

    fn zoom_by(&mut self, step: f32) {
        self.zoom = self.font_size() + step - self.config.style.font.size;
        self.zoom = self.font_size() - self.config.style.font.size;
    }

    /// Opens a terminal in a new tab.
    fn open_tab(&mut self, ctx: &egui::Context, cwd: Option<PathBuf>, destination: Destination) -> Option<TermId> {
        let section = match destination {
            Destination::WithActive => self.model.active_section(),
            Destination::In(section) => section,
        };
        self.open(ctx, cwd, |model, id, name| model.open_in_new_tab(id, name, section))
    }

    /// Opens a terminal next to the active pane.
    fn split(&mut self, ctx: &egui::Context, cwd: Option<PathBuf>) -> Option<TermId> {
        self.open(ctx, cwd, |model, id, _| model.split_active(id))
    }

    /// Starts a shell. `add` puts it in the model, with the name for a new tab.
    fn open(
        &mut self,
        ctx: &egui::Context,
        cwd: Option<PathBuf>,
        add: impl FnOnce(&mut Model, TermId, &str),
    ) -> Option<TermId> {
        self.next_id += 1;
        let id = self.next_id;
        let size = self
            .model
            .active_term()
            .and_then(|t| self.sessions.get(&t))
            .map_or(Size { cols: 100, rows: 30, cell_w: 8, cell_h: 16 }, |s| s.size);
        let name = tab_name(cwd.as_deref());
        let wake = ctx.clone();
        let shell = self.paths.shell.as_deref();
        match Session::spawn(id, shell, cwd.clone(), size, self.tx.clone(), Arc::new(move || wake.request_repaint())) {
            Ok(session) => {
                self.opened = true;
                self.sessions.insert(id, session);
                self.views.insert(id, TermView::default());
                add(&mut self.model, id, &name);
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

    /// Shows the last chosen directories, or the dialog if there are none that exist.
    fn open_directory(&mut self, ctx: &egui::Context, destination: Destination) {
        let dirs = existing(&self.model.recent_dirs, DIRECTORY_CHECK, Path::is_dir);
        if dirs.is_empty() {
            return self.choose_directory(ctx, destination);
        }
        // The menu covers the sidebar, so nothing can be dropped there any more.
        egui::DragAndDrop::clear_payload(ctx);
        self.directory_menu = Some(DirectoryMenu::new(destination, dirs));
    }

    /// Lets the user choose a directory and opens it in a new tab. Blocks until the dialog closes.
    fn choose_directory(&mut self, ctx: &egui::Context, destination: Destination) {
        if let Some(dir) = (self.directory_dialog)(self.active_cwd()) {
            self.open_chosen(ctx, dir, destination);
        }
    }

    /// Opens one of the last chosen directories. It can have disappeared since the menu showed it, and then
    /// the shell would start somewhere else.
    fn open_recent(&mut self, ctx: &egui::Context, dir: PathBuf, destination: Destination) {
        if existing(std::slice::from_ref(&dir), DIRECTORY_CHECK, Path::is_dir).is_empty() {
            self.error = Some(t!("error.directory", path = dir.display()));
        } else {
            self.open_chosen(ctx, dir, destination);
        }
    }

    fn open_chosen(&mut self, ctx: &egui::Context, dir: PathBuf, destination: Destination) {
        self.model.remember_dir(dir.clone());
        self.open_tab(ctx, Some(dir), destination);
    }

    /// Runs a command of the menu, each of which closes it.
    fn run_from_menu(&mut self, ctx: &egui::Context, command: Command) {
        self.directory_menu = None;
        self.run(ctx, command);
        // The terminal gets the focus back.
        ctx.request_repaint();
    }

    /// Where a new tab opens if the user did not choose a directory.
    fn new_tab_dir(&self) -> Option<PathBuf> {
        let current = match self.config.style.general.new_tab_directory {
            NewTabDirectory::Workspace => None,
            NewTabDirectory::Current => self.active_cwd(),
        };
        // There is no current directory without a tab, or if macOS does not tell it.
        current.or_else(|| self.paths.home.as_deref().map(workspace_dir))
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

    /// Closes a pane, or a tab with all its panes. Asks for a second try while Claude Code runs in it.
    fn request_close(&mut self, target: Target) {
        let panes: Vec<_> = match target {
            Target::Section(_) => return,
            Target::Pane(id) => self.model.pane_mut(id).map(|p| (p.id, p.agent)).into_iter().collect(),
            Target::Tab(id) => {
                let tab = self.model.tabs.iter().find(|t| t.id == id);
                tab.into_iter().flat_map(|t| &t.panes).map(|p| (p.id, p.agent)).collect()
            }
        };
        if panes.iter().any(|p| p.1) && self.close_armed() != Some(target) {
            self.close_armed = Some((target, Instant::now()));
            return;
        }
        for (id, _) in panes {
            self.close(id);
        }
    }

    /// What a second try to close would close now, although an agent is running.
    fn close_armed(&self) -> Option<Target> {
        self.close_armed.filter(|(_, at)| at.elapsed() < Duration::from_secs(3)).map(|(target, _)| target)
    }

    fn exists(&self, target: Target) -> bool {
        match target {
            Target::Section(id) => self.model.section(id).is_some(),
            Target::Tab(id) => self.model.tabs.iter().any(|tab| tab.id == id),
            Target::Pane(id) => self.model.tab_with(id).is_some(),
        }
    }

    fn start_rename(&mut self, target: Target) {
        // The name is typed in the row of the target, so that row must show.
        // Agents have theirs in the list of all agents.
        match target {
            Target::Section(id) => self.model.expand_to(self.model.section(id).and_then(|s| s.parent)),
            Target::Tab(id) => {
                self.model.expand_to(self.model.tabs.iter().find(|t| t.id == id).and_then(|t| t.section));
            }
            Target::Pane(_) => self.model.agents_collapsed = false,
        }
        let text = match target {
            Target::Section(id) => self.model.section(id).map(|s| s.name.clone()),
            Target::Tab(id) => self.model.tabs.iter().find(|t| t.id == id).map(|t| t.label().to_owned()),
            Target::Pane(id) => self.model.pane_mut(id).map(|t| t.agent_label().to_owned()),
        };
        self.rename = text.map(|text| Rename::new(target, text));
    }

    /// Ends the rename if the sidebar no longer shows its target, because only the text field ends it otherwise.
    fn cancel_stale_rename(&mut self, ctx: &egui::Context) {
        let Some(rename) = &self.rename else { return };
        let shown = match rename.target() {
            Target::Section(_) | Target::Tab(_) => self.exists(rename.target()),
            Target::Pane(id) => !self.model.agents_collapsed && self.model.agents().any(|(_, pane)| pane.id == id),
        };
        if !shown {
            self.rename = None;
            // The terminal gets the focus back in the next frame.
            ctx.request_repaint();
        }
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
                        let c = colors::indexed(index, s.term.lock().colors(), &self.config.style.colors);
                        s.reply(format(Rgb { r: c.r(), g: c.g(), b: c.b() }).into_bytes());
                    }
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    if let Some(s) = self.sessions.get(&id) {
                        s.reply(format(s.size.into()).into_bytes());
                    }
                }
                TermEvent::Exit | TermEvent::ChildExit(_) => self.close(id),
                _ => {}
            }
        }
    }

    /// Checks foreground processes to track Claude Code starting and stopping, and to update tab names.
    fn poll_processes(&mut self) {
        let running = self.paths.claude.as_deref().map(process::sessions_in).unwrap_or_default();
        // What the panes show: IDs of their own sessions, and processes of attached ones.
        let (mut ids, mut shown) = (Vec::new(), Vec::new());
        for (&id, session) in &self.sessions {
            let Some(pid) = session.foreground_pid() else { continue };
            // This fails for root processes and during process switches. Keep the previous state.
            let Some(argv) = process::argv(pid) else { continue };
            let cwd = process::cwd(pid);
            let name = cwd.as_deref().map(process::auto_name);
            let agent = process::is_claude(&argv);
            if let Some(pane) = self.model.pane_mut(id) {
                pane.agent = agent;
                let claude = self.paths.claude.as_deref().filter(|_| agent);
                let session = claude.and_then(|dir| process::session_in(dir, pid));
                let attached = process::attached(&running, &argv, &pane.title).filter(|_| agent);
                pane.status = attached.map_or_else(|| session.as_ref().and_then(|s| s.1), |s| s.status);
                ids.extend(session.as_ref().map(|s| s.0.clone()));
                shown.extend(attached.map(|s| s.pid));
                // Only once, because Claude Code can change its directory. With the session, so that they belong together.
                if session.is_some() && pane.args_pid != Some(pid) {
                    pane.args = process::claude_args(&argv, cwd.as_deref());
                    pane.args_pid = Some(pid);
                }
                pane.set_session(session.map(|s| s.0), attached.map(|s| s.attached()));
            }
            if let Some(name) = name {
                self.model.set_auto_name(id, name);
            }
            if let (Some(pane), Some(_)) = (self.model.pane_mut(id), &cwd) {
                pane.cwd = cwd;
            }
        }
        self.find_other_agents(&running, &ids, &shown);
    }

    /// Lists the sessions that no pane shows. `ids` and `shown` are those of the panes.
    fn find_other_agents(&mut self, running: &[ClaudeSession], ids: &[String], shown: &[i32]) {
        let in_pane = |pid| process::info(pid).is_some_and(|p| self.sessions.values().any(|s| s.tty == Some(p.tty)));
        let others = running.iter().filter(|s| {
            !shown.contains(&s.pid) && !s.id.as_ref().is_some_and(|id| ids.contains(id)) && !in_pane(s.pid)
        });
        let mut others: Vec<_> = others.map(|s| s.describe()).collect();
        // A pane keeps its agent while its process cannot be read, and then `shown` lacks the session.
        let listed = |job: &str| {
            let mut panes = self.model.agents().filter_map(|(_, pane)| pane.attached.as_ref());
            panes.any(|attached| attached.job.as_deref() == Some(job))
        };
        others.retain(|agent| !agent.job.as_deref().is_some_and(listed));
        self.model.others = others;
    }

    /// Notifies about agents that started to need an answer since the last call.
    fn notify(&mut self, ctx: &egui::Context) {
        // Also while the settings window has the focus.
        let front = ctx.input(|i| i.raw.viewports.values().any(|window| window.focused == Some(true)));
        // Only the instance that owns the state tells about background sessions, because all of them list the same.
        let (background, enabled) = (self.storage.owned(), self.config.style.claude.notify);
        self.notifications.update(&self.model, background, front, enabled);
        if self.config.settings.is_some() {
            self.notifications.check_permission();
        }
    }

    /// Shows the agent of a notification, as a click in the sidebar does.
    fn show_agent(&mut self, ctx: &egui::Context, agent: Agent) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.directory_menu = None;
        // As with a click, a name being typed is complete.
        ctx.memory_mut(|memory| memory.focused().into_iter().for_each(|id| memory.surrender_focus(id)));
        self.run(
            ctx,
            match agent {
                Agent::Pane(id) => Command::Focus(id),
                Agent::Job(job) => Command::Attach(job),
            },
        );
        ctx.request_repaint();
    }

    /// The one place that runs commands.
    fn run(&mut self, ctx: &egui::Context, command: Command) {
        match command {
            Command::Open(destination) => {
                self.open_tab(ctx, self.new_tab_dir(), destination);
            }
            Command::OpenDirectory(destination) => self.open_directory(ctx, destination),
            Command::ChooseDirectory(destination) => self.choose_directory(ctx, destination),
            Command::OpenRecent(dir, destination) => self.open_recent(ctx, dir, destination),
            Command::ClearRecent => self.model.recent_dirs.clear(),
            Command::CloseMenu => self.directory_menu = None,
            Command::NewSection(parent) => {
                let id = self.model.add_section(parent, t!("sidebar.new_section"));
                self.start_rename(Target::Section(id));
            }
            Command::ToggleSection(id) => self.model.toggle_section(id),
            Command::DeleteSection(id) => self.model.delete_section(id),
            Command::MoveTab(id, section, before) => self.model.move_tab(id, section, before),
            Command::MovePane(id, tab) => self.model.move_pane(id, tab),
            Command::MovePaneToNewTab(id, section) => {
                let name = tab_name(self.model.pane_mut(id).and_then(|pane| pane.cwd.as_deref()));
                self.model.move_pane_to_new_tab(id, &name, section);
            }
            Command::MoveSection(id, parent, before) => self.model.move_section(id, parent, before),
            Command::Split => {
                self.split(ctx, self.active_cwd());
            }
            Command::Close => {
                if let Some(id) = self.model.active_term() {
                    self.request_close(Target::Pane(id));
                }
            }
            Command::CloseTab(id) => self.request_close(Target::Tab(id)),
            Command::RenameAgent => {
                if let Some(pane) = self.model.active_pane().filter(|t| t.agent) {
                    self.start_rename(Target::Pane(pane.id));
                }
            }
            Command::RenameTab => {
                if let Some(tab) = self.model.tabs.get(self.model.active) {
                    self.start_rename(Target::Tab(tab.id));
                }
            }
            Command::StartRename(target) => self.start_rename(target),
            Command::SetName(Target::Section(id), name) => self.model.rename_section(id, &name),
            Command::SetName(Target::Tab(id), name) => self.model.rename_tab(id, &name),
            Command::SetName(Target::Pane(id), name) => self.model.rename_agent(id, &name),
            Command::Select(index) => self.model.select(index),
            Command::Focus(id) => self.model.focus(id),
            Command::Attach(job) => self.attach(ctx, &job),
            Command::ShowAgent(agent) => self.show_agent(ctx, agent),
            Command::CycleTab(step) => self.model.cycle(step),
            Command::CyclePane(step) => self.model.cycle_pane(step),
            Command::ToggleAgents => self.model.agents_collapsed = !self.model.agents_collapsed,
            Command::SetWidths(widths) => {
                for (id, width) in widths {
                    if let Some(pane) = self.model.pane_mut(id) {
                        pane.width = width;
                    }
                }
            }
            Command::Zoom(step) => self.zoom_by(step),
            Command::ResetZoom => self.zoom = 0.0,
            Command::OpenSettings => self.config.open_settings(ctx),
            Command::Update => {
                if self.updates.click(self.model.agents().next().is_some()) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Command::DismissError => self.error = None,
            Command::CopyUnresumed(id) => {
                if let Some(unresumed) = self.model.pane_mut(id).and_then(|pane| pane.unresumed.take()) {
                    ctx.copy_text(unresumed.command);
                }
            }
        }
    }

    fn update_button(&mut self, ui: &mut Ui) {
        let Some(button) = self.updates.button() else { return };
        if update_button(ui, button, &self.config.style.colors) {
            self.run(&ui.ctx().clone(), Command::Update);
        }
    }
}

/// Automatic name of a new tab. `~` until the directory is known.
fn tab_name(cwd: Option<&Path>) -> String {
    cwd.map_or_else(|| "~".into(), process::auto_name)
}

/// Shows the dialog of macOS.
fn directory_dialog(start: Option<PathBuf>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(t!("sidebar.choose_directory")).set_can_create_directories(true);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

/// The directories that exist, in the same order. Asks in threads, because a disk that does not answer
/// would block the window. Those without an answer after `limit` count as missing.
fn existing(dirs: &[PathBuf], limit: Duration, exists: fn(&Path) -> bool) -> Vec<PathBuf> {
    let (tx, rx) = mpsc::channel();
    for (i, dir) in dirs.iter().cloned().enumerate() {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send((i, exists(&dir))));
    }
    drop(tx);
    let end = Instant::now() + limit;
    let mut found = vec![false; dirs.len()];
    while let Ok((i, exists)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        found[i] = exists;
    }
    dirs.iter().zip(found).filter(|(_, found)| *found).map(|(dir, _)| dir.clone()).collect()
}

/// The parts of a frame, without `eframe::Frame` so that tests can call them.
impl App {
    /// Handles events, polling and shortcuts, before drawing.
    fn step(&mut self, ctx: &egui::Context) {
        self.drain_events(ctx);
        if let Some(e) = self.updates.handle_events() {
            self.error = Some(e);
        }
        for agent in self.notifications.clicked() {
            self.run(ctx, Command::ShowAgent(agent));
        }
        if self.last_poll.elapsed() >= POLL {
            self.last_poll = Instant::now();
            self.config.reload(ctx, self.paths.home.as_deref());
            self.poll_processes();
            self.notify(ctx);
            self.save();
        }
        ctx.request_repaint_after(POLL);
        // Counts to reach all of them, also those in tabs that do not show.
        if self.sessions.values().filter(|s| s.type_held()).count() > 0 {
            ctx.request_repaint_after(SHELL_POLL);
        }
        if let Some(menu) = &mut self.directory_menu {
            if let Some(command) = menu.keys(ctx) {
                self.run_from_menu(ctx, command);
            }
        } else if self.rename.is_none() {
            for command in command::shortcuts(ctx) {
                self.run(ctx, command);
                if self.directory_menu.is_some() {
                    // The menu gets the keys now, also if this frame started a rename before.
                    self.rename = None;
                    break;
                }
            }
        }
        // If no shell could start, stay open to show why until the user dismisses it.
        if self.model.tabs.is_empty() && (self.opened || self.error.is_none()) {
            self.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Draws the window.
    fn show(&mut self, ui: &mut Ui) {
        // Decide this before the sidebar, so the Enter that confirms a name
        // does not reach the terminal in the same frame.
        let focused = self.rename.is_none() && self.directory_menu.is_none();
        self.cancel_stale_rename(ui.ctx());
        let title = self.model.tabs.get(self.model.active).map_or_else(String::new, |tab| tab.label().to_owned());
        let fill = ui.visuals().panel_fill;
        title_bar(ui, &title, BOLD, fill, self.config.style.colors.muted, |ui| self.update_button(ui));
        let denied = self.notifications.denied();
        if let Err(e) = self.config.settings_window(&ui.ctx().clone(), self.paths.home.as_deref(), denied) {
            self.error = Some(e);
        }
        // When the configured width changes, forget the width set by dragging.
        let width = self.config.style.layout.sidebar_width;
        let sidebar = Sidebar::new(&self.model, &self.config.style.colors, self.close_armed(), &mut self.rename);
        let commands = egui::Panel::left(egui::Id::unique(("sidebar", width.to_bits())))
            .default_size(width)
            .show(ui, |ui| sidebar.show(ui))
            .inner;
        if !commands.is_empty() {
            // The sidebar shows the result in the next frame.
            ui.ctx().request_repaint();
        }
        // Before the tabs and panes, so that they show the result in this frame.
        for command in commands {
            self.run(&ui.ctx().clone(), command);
        }
        // Above the notices, so that those do not move the tabs.
        let tab_bar = TabBar { model: &self.model, colors: &self.config.style.colors, close_armed: self.close_armed() };
        let commands = tab_bar.show(ui);
        if !commands.is_empty() {
            // The row and the sidebar show the result in the next frame.
            ui.ctx().request_repaint();
        }
        for command in commands {
            self.run(&ui.ctx().clone(), command);
        }
        let font_size = self.font_size();
        let colors = &self.config.style.colors;
        let notices = Notices {
            colors,
            close_armed: self.close_armed().filter(|&target| self.exists(target)),
            update: self.updates.button().filter(|_| self.updates.ready()),
            config_error: self.config.error.as_deref(),
            error: self.error.as_deref(),
        };
        let panes = self.model.tabs.get(self.model.active).map(|tab| Panes {
            tab,
            sessions: &mut self.sessions,
            views: &mut self.views,
            style: &self.config.style,
            font_size,
            focused,
        });
        let mut commands = Vec::new();
        let fill = colors.background.gamma_multiply(colors.background_opacity);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
            commands.extend(notices.show(ui));
            if let Some(panes) = panes {
                commands.extend(panes.show(ui));
            }
        });
        // After drawing, so the next frame shows the result.
        for command in commands {
            self.run(&ui.ctx().clone(), command);
        }
        if let Some(menu) = &mut self.directory_menu {
            let command = menu.show(ui.ctx(), self.paths.home.as_deref(), &self.config.style.colors);
            if let Some(command) = command {
                self.run_from_menu(&ui.ctx().clone(), command);
            }
        } else {
            directory_menu::cover_after_click(ui.ctx());
        }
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
        if let Err(e) = self.config.save_on_exit(self.paths.home.as_deref()) {
            self.error = Some(e);
        }
        self.poll_processes();
        self.save();
        self.notifications.remove_on_exit();
        self.updates.install_on_exit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Item;
    use crate::notify::{self, Request};
    use crate::state::{State, Store};
    use crate::ui::icons::{self, Icon};
    use crate::update::{self, Update};
    use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};
    use std::os::unix::fs::PermissionsExt;

    pub(super) const CMD: Modifiers = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
    const SHIFT_CMD: Modifiers = Modifiers { shift: true, ..CMD };

    /// A temporary home directory, removed at the end of the test.
    pub(super) struct Home(pub(super) PathBuf);

    impl Home {
        /// `test` must be unique, because tests run at the same time.
        pub(super) fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("cabostty-app-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let home = Self(dir.canonicalize().unwrap());
            home.configure("");
            home
        }

        /// Never resumes, because that would type `claude` into a shell and could start the real one.
        pub(super) fn configure(&self, config: &str) {
            let dir = self.0.join(".config/cabostty");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.toml"), format!("[claude]\nresume = false\n{config}")).unwrap();
        }

        /// Writes the file of a Claude Code process. `session` is JSON without the braces.
        pub(super) fn write_session(&self, pid: i32, session: &str) {
            let dir = self.0.join(".claude/sessions");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{pid}.json")), format!("{{{session}}}")).unwrap();
        }

        /// Where new tabs open by default, and the first one always.
        fn first_dir(&self) -> PathBuf {
            self.0.join(".cabostty/ws")
        }

        /// A shell that ignores the configuration of the user, and finds programs in `bin` first.
        /// With that configuration, the shells of all tests wait for each other to lock the history file.
        fn shell(&self) -> PathBuf {
            let shell = self.0.join("shell");
            let home = self.0.display();
            let script = format!("#!/bin/sh\nHOME='{home}' PATH='{home}/bin':/usr/bin:/bin exec /bin/zsh -f\n");
            std::fs::write(&shell, script).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
            shell
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The app with real shells but without a window. Input goes in as egui events.
    struct Harness {
        app: App,
        ctx: egui::Context,
        time: f64,
        /// Texts drawn in the last frame, without the icons.
        texts: Vec<(String, Rect)>,
        /// Glyphs of the icons drawn in the last frame.
        icons: Vec<(String, Rect)>,
        /// Texts of the last frame that are cut off at the top or bottom.
        cut_off: Vec<String>,
        /// Filled rectangles drawn in the last frame.
        fills: Vec<Rect>,
        /// Lines and outlines in the accent color drawn in the sidebar in the last frame, such as where a dragged
        /// row will go.
        hints: Vec<Rect>,
        /// Colors of the texts drawn in the last frame.
        text_colors: Vec<(String, egui::Color32)>,
        /// Centers of the dots in the accent color drawn in the last frame.
        alerts: Vec<Pos2>,
        /// Size of the window.
        window: egui::Vec2,
        fullscreen: bool,
        /// The window has the focus.
        focused: bool,
        /// The last text copied to the clipboard.
        copied: Option<String>,
        /// The app asked to close the window in the last frame.
        closing: bool,
        // Dropped last, after the shells.
        home: Home,
    }

    impl Harness {
        fn new(test: &str) -> Self {
            Self::start(Home::new(test))
        }

        fn start(home: Home) -> Self {
            let ctx = egui::Context::default();
            let claude = Some(home.0.join(".claude"));
            let paths = Paths { home: Some(home.0.clone()), claude, shell: Some(home.shell()) };
            let app = App::start(&ctx, paths);
            let mut h = Self {
                app,
                ctx,
                time: 0.0,
                texts: vec![],
                icons: vec![],
                cut_off: vec![],
                fills: vec![],
                hints: vec![],
                text_colors: vec![],
                alerts: vec![],
                window: vec2(1100.0, 700.0),
                fullscreen: false,
                focused: false,
                copied: None,
                closing: false,
                home,
            };
            h.frame(vec![]);
            h
        }

        /// Quits and starts again with the same home directory.
        fn restart(self) -> Self {
            let Self { mut app, home, .. } = self;
            eframe::App::on_exit(&mut app);
            drop(app);
            Self::start(home)
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, self.window));
            let mut raw = egui::RawInput { screen_rect, time: Some(self.time), events, ..Default::default() };
            let window = raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            (window.fullscreen, window.focused) = (Some(self.fullscreen), Some(self.focused));
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(raw, |ui| {
                app.step(ui.ctx());
                app.show(ui);
            });
            output.textures_delta.clear();
            for command in output.platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    self.copied = Some(text);
                }
            }
            let close = egui::ViewportCommand::Close;
            self.closing = output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&close);
            self.texts.clear();
            self.icons.clear();
            self.cut_off.clear();
            self.fills.clear();
            self.hints.clear();
            self.text_colors.clear();
            self.alerts.clear();
            let accent = self.app.config.style.colors.accent;
            let icons = egui::FontFamily::Name(icons::FAMILY.into());
            for clipped in output.shapes {
                match clipped.shape {
                    Shape::Text(text) if text.galley.job.sections.iter().any(|s| s.format.font_id.family == icons) => {
                        self.icons.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
                    }
                    Shape::Text(text) => {
                        if let Some(section) = text.galley.job.sections.first() {
                            let color = match section.format.color {
                                egui::Color32::PLACEHOLDER => text.fallback_color,
                                color => color,
                            };
                            self.text_colors.push((text.galley.text().to_owned(), color));
                        }
                        let ink = text.visual_bounding_rect();
                        let clip = clipped.clip_rect;
                        if ink.top() < clip.top() || ink.bottom() > clip.bottom() {
                            self.cut_off.push(text.galley.text().to_owned());
                        }
                        self.texts.push((text.galley.text().to_owned(), ink));
                    }
                    Shape::Rect(shape) if shape.fill != egui::Color32::TRANSPARENT => self.fills.push(shape.rect),
                    Shape::Rect(shape) if shape.stroke.color == accent => self.hints.push(shape.rect),
                    Shape::LineSegment { points: [a, b], stroke } if a.y == b.y && stroke.color == accent => {
                        self.hints.push(Rect::from_two_pos(a, b));
                    }
                    Shape::Circle(shape) if shape.fill == accent => self.alerts.push(shape.center),
                    _ => {}
                }
            }
            // The active pane has such a line too.
            let sidebar = self.app.config.style.layout.sidebar_width;
            self.hints.retain(|hint| hint.left() < sidebar);
        }

        /// Draws a frame that also reads the configuration, checks the processes and saves.
        fn poll(&mut self) {
            self.app.last_poll -= POLL;
            self.frame(vec![]);
        }

        fn wait(&mut self, what: &str, ok: impl Fn(&App) -> bool) {
            let end = Instant::now() + Duration::from_secs(30);
            loop {
                self.poll();
                if ok(&self.app) {
                    return;
                }
                assert!(Instant::now() < end, "timeout: {what}\n{}", screen(&self.app));
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn press(&mut self, modifiers: Modifiers, key: Key) {
            self.frame(vec![key_event(modifiers, key)]);
        }

        fn enter(&mut self, text: &str) {
            self.frame(vec![Event::Text(text.into()), key_event(Modifiers::NONE, Key::Enter)]);
        }

        /// Waits until the shell of the active pane runs commands and its directory is known.
        fn wait_for_shell(&mut self) {
            self.enter("echo ready-$((40+2))");
            self.wait("the shell started", |app| screen(app).contains("ready-42"));
            self.wait("the directory is known", |app| app.active_cwd().is_some());
        }

        /// Runs something that looks like Claude Code in the active pane.
        fn run_claude(&mut self) {
            // Symlink instead of copying: macOS kills copied system binaries.
            std::os::unix::fs::symlink("/bin/sleep", self.home.0.join("claude")).unwrap();
            self.wait_for_shell();
            let command = format!("'{}' 600", self.home.0.join("claude").display());
            self.enter(&command);
            self.wait("claude started", |app| app.model.active_pane().unwrap().agent);
        }

        /// Kills what runs in the foreground of the active pane.
        fn kill(&self) {
            let id = self.app.model.active_term().unwrap();
            let pid = self.app.sessions[&id].foreground_pid().unwrap();
            assert!(std::process::Command::new("/bin/kill").args(["-9", &pid.to_string()]).status().unwrap().success());
        }

        fn click(&mut self, pos: Pos2) {
            // Too late to be a double click with the one before.
            self.time += 1.0;
            self.frame(vec![Event::PointerMoved(pos)]);
            self.click_again(pos);
        }

        fn click_again(&mut self, pos: Pos2) {
            for pressed in [true, false] {
                let modifiers = Modifiers::NONE;
                self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }]);
            }
        }

        /// Position of a tab in the sidebar.
        fn row(&mut self, label: &str) -> Pos2 {
            self.frame(vec![]);
            // The title bar shows the label too.
            let area = Rect::from_min_max(pos2(0.0, 28.0), pos2(self.app.config.style.layout.sidebar_width, 700.0));
            let row = self.texts.iter().find(|(text, rect)| text == label && area.contains_rect(*rect));
            row.unwrap_or_else(|| panic!("{label} is not in {:?}", self.texts)).1.center()
        }

        /// Where this icon was drawn in the last frame.
        fn find_icons(&self, icon: Icon) -> Vec<Pos2> {
            let glyph = icon.glyph().to_string();
            self.icons.iter().filter(|(text, _)| *text == glyph).map(|(_, rect)| rect.center()).collect()
        }

        /// A button beside the heading of the sidebar, which comes before all other icons.
        fn top_button(&mut self, icon: Icon) -> Pos2 {
            self.frame(vec![]);
            *self.find_icons(icon).first().unwrap_or_else(|| panic!("no {icon:?} in {:?}", self.icons))
        }

        /// Clicks the × of a tab, which shows while the pointer is on its row.
        fn click_close(&mut self, label: &str) {
            let row = self.row(label);
            self.frame(vec![Event::PointerMoved(row)]);
            let cross = self.find_icons(Icon::Close).into_iter().find(|c| (c.y - row.y).abs() < 11.0);
            let cross = cross.unwrap_or_else(|| panic!("no × for {label}"));
            self.click(cross);
        }

        /// Renames the active tab.
        fn rename(&mut self, name: &str) {
            self.press(CMD, Key::R);
            self.enter(name);
            assert_eq!(self.app.model.tabs[self.app.model.active].name.as_deref(), Some(name));
        }

        /// Terminals by tab.
        fn ids(&self) -> Vec<Vec<TermId>> {
            self.app.model.tabs.iter().map(|t| t.panes.iter().map(|p| p.id).collect()).collect()
        }

        /// Index of the active tab and of its active pane.
        fn active(&self) -> (usize, usize) {
            let model = &self.app.model;
            (model.active, model.tabs[model.active].active)
        }

        fn size(&self, id: TermId) -> Size {
            self.app.sessions[&id].size
        }
    }

    pub(super) fn key_event(modifiers: Modifiers, key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// Text in the active terminal.
    fn screen(app: &App) -> String {
        app.model.active_term().and_then(|id| app.sessions.get(&id)).map(text_in).unwrap_or_default()
    }

    /// Text in a terminal.
    pub(super) fn text_in(session: &Session) -> String {
        let term = session.term.lock();
        term.renderable_content().display_iter.map(|c| c.c).collect()
    }

    #[test]
    fn starts_with_one_tab() {
        let home = Home::new("start");
        home.configure("[font]\nsize = 20");
        let mut h = Harness::start(home);
        assert_eq!(h.ids(), [[1]]);
        assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()));
        assert_eq!(h.app.config.style.font.size, 20.0, "the configuration must come from the given home");

        h.poll();
        assert_eq!(h.ids(), [[1]]);
        assert_eq!((&h.app.error, &h.app.config.error), (&None, &None));
        assert!(h.home.0.join("Library/Application Support/cabostty/state.json").is_file());
    }

    #[test]
    fn shortcuts_open_split_and_close() {
        let mut h = Harness::new("open");
        h.wait_for_shell();
        h.press(CMD, Key::T);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));
        assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()));

        h.press(CMD, Key::Num1);
        let full = h.size(1).cols;
        h.press(CMD, Key::D);
        assert_eq!((h.ids(), h.active()), (vec![vec![1, 3], vec![2]], (0, 1)));
        assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()), "opens in the same directory");
        assert!(h.size(1).cols <= full / 2 && h.size(1).cols.abs_diff(h.size(3).cols) <= 1, "side by side");

        h.press(CMD, Key::W);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (0, 0)));
        assert_eq!(h.size(1).cols, full, "the other pane takes the space");
        h.press(CMD, Key::W);
        assert_eq!(h.ids(), [[2]]);
        assert!(!h.closing);
        h.press(CMD, Key::W);
        assert!(h.app.model.tabs.is_empty() && h.app.sessions.is_empty() && h.app.views.is_empty());
        h.frame(vec![]);
        assert!(h.closing, "the window closes with the last terminal");
    }

    #[test]
    fn shortcuts_switch_tabs_and_panes() {
        let mut h = Harness::new("switch");
        h.press(CMD, Key::T);
        h.press(CMD, Key::T);
        h.press(CMD, Key::D);
        h.press(CMD, Key::D);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2], vec![3, 4, 5]], (2, 2)));

        let mut check = |steps: &[(Modifiers, Key, (usize, usize))]| {
            for &(modifiers, key, active) in steps {
                h.press(modifiers, key);
                assert_eq!(h.active(), active, "after {modifiers:?} {key:?}");
            }
        };
        check(&[
            (CMD, Key::CloseBracket, (2, 0)),
            (CMD, Key::CloseBracket, (2, 1)),
            (CMD, Key::OpenBracket, (2, 0)),
            (CMD, Key::OpenBracket, (2, 2)),
        ]);
        check(&[
            (CMD, Key::Num1, (0, 0)),
            (CMD, Key::Num2, (1, 0)),
            (CMD, Key::Num9, (1, 0)), // There is no ninth.
            (CMD, Key::Num3, (2, 2)),
        ]);
        // Depending on the keyboard layout, Shift turns brackets into curly ones.
        check(&[
            (SHIFT_CMD, Key::CloseBracket, (0, 0)),
            (SHIFT_CMD, Key::CloseCurlyBracket, (1, 0)),
            (SHIFT_CMD, Key::OpenBracket, (0, 0)),
            (SHIFT_CMD, Key::OpenCurlyBracket, (2, 2)),
        ]);
    }

    #[test]
    fn shortcuts_of_one_frame_act_on_what_the_earlier_ones_did() {
        let mut h = Harness::new("one-frame");
        h.press(CMD, Key::T);
        h.press(CMD, Key::D);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2, 3]], (1, 1)));

        // Opening comes before closing, so this closes the new terminal.
        h.frame(vec![key_event(CMD, Key::W), key_event(CMD, Key::T)]);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2, 3]], (1, 1)));
        // Switching comes before splitting.
        h.frame(vec![key_event(CMD, Key::D), key_event(SHIFT_CMD, Key::CloseBracket)]);
        assert_eq!((h.ids(), h.active()), (vec![vec![1, 5], vec![2, 3]], (0, 1)));
    }

    #[test]
    fn shortcuts_are_off_during_a_rename() {
        let mut h = Harness::new("rename-shortcuts");
        // Without an agent, there is nothing to rename.
        h.press(SHIFT_CMD, Key::R);
        assert!(h.app.rename.is_none());

        // The rename starts first, but the other shortcuts of the frame still work.
        h.frame(vec![key_event(CMD, Key::R), key_event(CMD, Key::T)]);
        assert!(h.app.rename.is_some());
        assert_eq!(h.ids(), [[1], [2]]);
        for key in [Key::T, Key::D, Key::W, Key::Plus, Key::Num1, Key::Comma] {
            h.press(CMD, key);
        }
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));
        assert!(h.app.font_size() == 13.0 && h.app.config.settings.is_none() && h.app.rename.is_some());
    }

    #[test]
    fn shortcut_opens_the_settings() {
        let mut h = Harness::new("settings");
        assert!(h.app.config.settings.is_none());
        h.press(CMD, Key::Comma);
        assert!(h.app.config.settings.is_some());
    }

    #[test]
    fn shortcuts_change_the_font_size() {
        let mut h = Harness::new("zoom");
        let normal = h.size(1);
        assert_eq!(h.app.font_size(), 13.0);
        h.press(CMD, Key::Plus);
        h.press(CMD, Key::Equals);
        assert_eq!(h.app.font_size(), 15.0);
        let large = h.size(1);
        assert!(large.cell_h > normal.cell_h && large.cols < normal.cols, "{normal:?} {large:?}");
        for _ in 0..3 {
            h.press(CMD, Key::Minus);
        }
        assert_eq!(h.app.font_size(), 12.0);
        h.press(CMD, Key::Num0);
        assert_eq!((h.app.font_size(), h.size(1)), (13.0, normal));
        assert_eq!(h.app.config.style.font.size, 13.0, "the setting stays");
    }

    #[test]
    fn sidebar_switches_and_renames() {
        let mut h = Harness::new("sidebar");
        h.rename("first");
        h.press(CMD, Key::T);
        h.rename("second");

        let row = h.row("first");
        h.click(row);
        assert_eq!((h.active(), h.app.rename.is_some()), ((0, 0), false));
        let row = h.row("second");
        h.click(row);
        assert_eq!((h.active(), h.app.rename.is_some()), ((1, 0), false));

        let row = h.row("first");
        h.click(row);
        h.click_again(row);
        assert!(h.app.rename.is_some(), "a double click starts renaming");
        h.frame(vec![]);
        h.enter("third");
        let labels = |h: &Harness| h.app.model.tabs.iter().map(|t| t.label().to_owned()).collect::<Vec<_>>();
        assert!(h.app.rename.is_none());
        assert_eq!(labels(&h), ["third", "second"]);

        h.press(CMD, Key::R);
        h.frame(vec![Event::Text("fourth".into())]);
        h.press(Modifiers::NONE, Key::Escape);
        assert!(h.app.rename.is_none());
        assert_eq!(labels(&h), ["third", "second"], "Escape cancels");

        h.click_close("third");
        assert_eq!(labels(&h), ["second"]);
    }

    #[test]
    fn a_selection_in_the_sidebar_shows_in_the_panes_in_the_same_frame() {
        let mut h = Harness::new("same-frame");
        h.rename("first");
        h.press(CMD, Key::T);
        // Only the panes that are drawn follow the font size.
        let old = h.size(1);
        h.press(CMD, Key::Plus);
        assert_eq!(h.size(1), old);
        let row = h.row("first");
        // `click` ends with the frame that releases the button.
        h.click(row);
        assert_eq!(h.active(), (0, 0));
        assert_ne!(h.size(1), old, "the pane was not drawn in the frame of the click");
    }

    #[test]
    fn sidebar_focuses_and_renames_agents() {
        let mut h = Harness::new("sidebar-agent");
        h.run_claude();
        h.press(SHIFT_CMD, Key::R);
        h.enter("helper");
        h.press(CMD, Key::T);
        assert_eq!(h.active(), (1, 0));

        // Below its tab.
        let row = h.row("helper");
        h.click(row);
        assert_eq!(h.active(), (0, 0));

        // In the list of agents, which comes last.
        h.press(CMD, Key::Num2);
        h.frame(vec![]);
        let row = h.texts.iter().rfind(|(text, rect)| text == "helper" && rect.right() < 300.0).unwrap().1.center();
        h.click(row);
        assert_eq!((h.active(), h.app.rename.is_some()), ((0, 0), false));
        h.click_again(row);
        assert!(h.app.rename.is_some(), "a double click starts renaming");
        h.frame(vec![]);
        h.enter("other");
        assert!(h.app.rename.is_none());
        assert_eq!(h.app.model.active_pane().unwrap().agent_name.as_deref(), Some("other"));
    }

    #[test]
    fn an_agent_in_a_split_leaves_the_panes_as_they_are() {
        let mut h = Harness::new("agent-split");
        std::os::unix::fs::symlink("/bin/sleep", h.home.0.join("claude")).unwrap();
        let claude = format!("'{}' 600\r", h.home.0.join("claude").display());
        h.wait_for_shell();
        for _ in 0..2 {
            h.press(CMD, Key::D);
            h.wait_for_shell();
        }
        h.rename("split");
        h.press(CMD, Key::T);
        h.wait_for_shell();
        assert_eq!(h.ids(), [vec![1, 2, 3], vec![4]]);

        // The agent runs in the middle pane, while the focus is there, next to it or in another tab.
        for focused in [2, 3, 4] {
            h.app.model.focus(focused);
            h.poll();
            let layout = |app: &App| {
                let of_pane = |p: &crate::model::Pane| (p.id, p.width);
                let tabs = app.model.tabs.iter();
                let tabs = tabs
                    .map(|t| (t.id, t.label().to_owned(), t.active, t.panes.iter().map(of_pane).collect::<Vec<_>>()));
                (app.model.active, tabs.collect::<Vec<_>>())
            };
            let before = layout(&h.app);
            assert_eq!(before.1[0].3, [(1, 0.5), (2, 0.25), (3, 0.25)]);
            let agents = |app: &App| app.model.agents().map(|(_, p)| p.id).collect::<Vec<_>>();
            for _ in 0..2 {
                h.app.sessions[&2].write(claude.clone().into_bytes());
                h.wait("claude started", |app| agents(app) == [2]);
                h.poll();
                assert_eq!(layout(&h.app), before, "after a start with the focus in {focused}");

                // Below its tab, and in the list of agents by the name of the tab.
                let y = |text: &str, last: bool| {
                    let sidebar = h.app.config.style.layout.sidebar_width;
                    let mut rows =
                        h.texts.iter().filter(|(t, rect)| t == text && rect.right() < sidebar && rect.top() > 28.0);
                    let row = if last { rows.next_back() } else { rows.next() };
                    row.unwrap_or_else(|| panic!("{text} is not in {:?}", h.texts)).1.top()
                };
                let rows = [
                    y("split", false),
                    y("Claude", false),
                    y(&t!("sidebar.agents", count = 1), false),
                    y("split", true),
                ];
                assert!(rows.is_sorted_by(|a, b| a < b), "{rows:?}");

                h.app.sessions[&2].write(b"\x03".to_vec());
                h.wait("claude stopped", |app| agents(app).is_empty());
                h.poll();
                assert_eq!(layout(&h.app), before, "after a stop with the focus in {focused}");
            }
        }
    }

    /// Runs something that looks like Claude Code outside cabostty. Ends with the test.
    pub(super) struct Outside(std::process::Child);

    impl Outside {
        /// `session` is JSON without the braces.
        fn new(h: &Harness, session: &str) -> Self {
            Self::start(&h.home, session)
        }

        pub(super) fn start(home: &Home, session: &str) -> Self {
            let program = home.0.join("outside/claude");
            if !program.exists() {
                std::fs::create_dir_all(program.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink("/bin/sleep", &program).unwrap();
            }
            let child = std::process::Command::new(program).arg("600").spawn().unwrap();
            home.write_session(child.id() as i32, session);
            Self(child)
        }

        pub(super) fn pid(&self) -> i32 {
            self.0.id() as i32
        }
    }

    impl Drop for Outside {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Harness {
        fn write_session(&self, pid: i32, session: &str) {
            self.home.write_session(pid, session);
        }

        /// Names of the agents outside cabostty.
        fn others(&self) -> Vec<&str> {
            self.app.model.others.iter().map(|o| o.label.as_str()).collect()
        }

        fn shows(&self, text: &str) -> bool {
            self.texts.iter().any(|(t, _)| t == text)
        }
    }

    #[test]
    fn sidebar_lists_agents_outside_cabostty() {
        let mut h = Harness::new("others");
        h.poll();
        assert_eq!(h.others(), [""; 0], "there is no directory");
        let heading = |count: usize| t!("sidebar.agents", count = count);
        assert!(!h.shows(&heading(0)));

        let first =
            Outside::new(&h, r#""name":"in background","kind":"bg","status":"idle","startedAt":99999999999998"#);
        let second = Outside::new(&h, r#""cwd":"/nonexistent/dir","kind":"interactive","startedAt":99999999999999"#);
        h.write_session(i32::MAX, r#""name":"ended""#);
        h.write_session(std::process::id() as i32, r#""name":"another program""#);
        h.poll();
        assert_eq!(h.others(), ["in background", "dir"]);
        assert_eq!(h.app.error, None);
        let detail = format!("{} · {}", t!("agent.idle"), t!("agent.background"));
        for text in [&heading(2), "in background", &detail, "dir", t!("agent.terminal")] {
            assert!(h.shows(text), "{text} is not in {:?}", h.texts);
        }
        for text in ["in background", "dir"] {
            h.click_text(text);
            assert_eq!(h.ids(), [[1]], "neither has an ID to open it with");
        }
        assert!(!h.shows(t!("sidebar.open_elsewhere")));
        // A click hides the tooltip until the pointer moves.
        let row = h.row("dir");
        h.time += 1.0;
        h.frame(vec![Event::PointerMoved(row + vec2(3.0, 0.0))]);
        h.time += 1.0;
        (0..3).for_each(|_| h.frame(vec![]));
        assert!(h.shows(t!("sidebar.open_elsewhere")), "{:?}", h.texts);

        h.click_text(&heading(2));
        h.frame(vec![]);
        assert!(h.shows(&heading(2)) && !h.shows("dir"), "collapsed");
        let mut h = h.restart();
        h.poll();
        assert!(h.shows(&heading(2)) && !h.shows("dir"), "still collapsed after a restart");
        h.click_text(&heading(2));
        h.frame(vec![]);
        assert!(h.shows("dir"));

        drop((first, second));
        h.poll();
        assert_eq!(h.others(), [""; 0]);
        assert!(!h.shows(&heading(2)) && !h.shows(&heading(0)), "nothing is left to list");
    }

    impl Harness {
        /// The names in the list of agents, from top to bottom. Empty while it is collapsed.
        fn listed(&mut self) -> Vec<String> {
            self.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
            let heading = self.row(&self.agents_heading());
            let (left, right) = (16.0, self.app.config.style.layout.sidebar_width);
            let below = self.texts.iter().filter(|(_, r)| r.top() > heading.y + 9.0 && r.right() < right);
            let mut below: Vec<_> = below.filter(|(_, r)| r.left() > left).collect();
            below.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
            // Each name stands above its details, which are smaller.
            let details = [t!("agent.working"), t!("agent.waiting"), t!("agent.idle"), t!("agent.terminal")];
            let names = below.into_iter().map(|(text, _)| text.clone());
            names.filter(|text| !details.iter().any(|d| text.starts_with(*d))).collect()
        }

        fn agents_heading(&self) -> String {
            let model = &self.app.model;
            t!("sidebar.agents", count = model.agents().count() + model.others.len())
        }

        fn heading_color(&mut self) -> egui::Color32 {
            self.frame(vec![]);
            let heading = self.agents_heading();
            self.text_colors.iter().find(|(text, _)| *text == heading).expect("the heading shows").1
        }

        fn toggle_agents(&mut self) {
            let heading = self.row(&self.agents_heading());
            self.click(heading);
            self.frame(vec![]);
        }

        /// Gives Claude Code in the active pane a session with this status.
        fn set_own_status(&mut self, status: &str) {
            let id = self.app.model.active_term().unwrap();
            let pid = self.app.sessions[&id].foreground_pid().unwrap();
            let session = r#""sessionId":"ed5aef47-9f7a-41b7-b774-429fb6d361e3","kind":"interactive""#;
            self.write_session(pid, &format!(r#"{session},"status":"{status}""#));
            self.poll();
        }
    }

    #[test]
    fn all_agents_are_in_one_list() {
        let mut h = Harness::new("one-list");
        h.rename("tab");
        h.run_claude();
        h.press(SHIFT_CMD, Key::R);
        h.enter("own");
        h.set_own_status("idle");
        h.frame(vec![]);
        assert!(h.shows(&t!("sidebar.agents", count = 1)), "only one of ours: {:?}", h.texts);
        assert_eq!(h.listed(), ["own"]);

        // One that needs an answer does not move up.
        let first = Outside::new(&h, r#""name":"first","status":"idle","startedAt":99999999999998"#);
        let second = Outside::new(&h, r#""name":"second","status":"waiting","startedAt":99999999999999"#);
        h.poll();
        assert_eq!(h.listed(), ["own", "first", "second"]);
        assert!(h.shows(&t!("sidebar.agents", count = 3)), "{:?}", h.texts);

        h.toggle_agents();
        assert_eq!(h.listed(), [""; 0]);
        assert!(h.shows(&t!("sidebar.agents", count = 3)));
        let below_tab = format!("own · {}", t!("agent.idle"));
        assert!(h.shows(&below_tab), "it still shows below its tab: {:?}", h.texts);

        drop((first, second));
        h.poll();
        h.frame(vec![]);
        assert!(h.shows(&t!("sidebar.agents", count = 1)));
        h.kill();
        h.wait("claude stopped", |app| app.model.agents().next().is_none());
        h.frame(vec![]);
        assert!(!h.texts.iter().any(|(text, _)| text.starts_with("Agents")), "{:?}", h.texts);
    }

    #[test]
    fn the_collapsed_heading_tells_that_an_agent_needs_an_answer() {
        let mut h = Harness::new("agents-alert");
        h.run_claude();
        h.set_own_status("idle");
        let outside = |status: &str| format!(r#""name":"outside","status":"{status}","startedAt":99999999999999"#);
        let other = Outside::new(&h, &outside("busy"));
        h.poll();
        let (accent, muted) = (h.app.config.style.colors.accent, h.app.config.style.colors.muted);
        h.toggle_agents();
        // Also while the pointer is still on the heading.
        h.set_own_status("waiting");
        assert_eq!(h.heading_color(), accent, "one of ours");
        h.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
        assert_eq!(h.heading_color(), accent);
        h.set_own_status("busy");
        assert_eq!(h.heading_color(), muted);
        h.write_session(other.pid(), &outside("waiting"));
        h.poll();
        assert_eq!(h.heading_color(), accent, "one outside");

        h.toggle_agents();
        h.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
        assert_eq!(h.heading_color(), muted, "the list shows which one");
        h.toggle_agents();
        h.write_session(other.pid(), &outside("idle"));
        h.poll();
        h.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
        assert_eq!(h.heading_color(), muted);
    }

    #[test]
    fn renaming_an_agent_expands_the_list() {
        let mut h = Harness::new("agents-rename");
        h.run_claude();
        h.toggle_agents();
        assert!(h.app.model.agents_collapsed);
        h.press(SHIFT_CMD, Key::R);
        assert!(!h.app.model.agents_collapsed && h.app.rename.is_some());
        h.frame(vec![Event::Text("typed".into())]);
        h.press(Modifiers::NONE, Key::Enter);
        assert!(h.app.rename.is_none());
        assert_eq!(h.app.model.active_pane().unwrap().agent_name.as_deref(), Some("typed"), "the field had the focus");
    }

    #[test]
    fn collapsing_the_list_ends_the_rename() {
        let mut h = Harness::new("agents-rename-collapse");
        h.run_claude();
        h.press(SHIFT_CMD, Key::R);
        h.frame(vec![Event::Text("typed".into())]);
        h.toggle_agents();
        assert!(h.app.model.agents_collapsed && h.app.rename.is_none());
        assert_eq!(h.app.model.active_pane().unwrap().agent_name.as_deref(), Some("typed"), "as for other clicks");

        // Also without a click that takes the focus from the field.
        h.press(SHIFT_CMD, Key::R);
        h.frame(vec![Event::Text("lost".into())]);
        h.app.run(&h.ctx.clone(), Command::ToggleAgents);
        h.frame(vec![]);
        assert!(h.app.model.agents_collapsed && h.app.rename.is_none());
        h.kill();
        h.wait("claude stopped", |app| app.model.agents().next().is_none());
        h.enter("echo typed-$((40+2))");
        h.wait("the terminal gets input", |app| screen(app).contains("typed-42"));
        h.press(CMD, Key::T);
        assert_eq!(h.ids(), [[1], [2]], "the shortcuts work");
    }

    #[test]
    fn an_update_shows_the_list_of_someone_who_collapsed_the_other_agents() {
        let state = r#"{"workspaces":[{"name":"a","tabs":[{}]},{"name":"b","tabs":[{}],"section":0}],
            "sections":[{"name":"work","collapsed":true}],"active":1,"zoom":2.0,"others_collapsed":true}"#;
        let mut h = start_with("others-collapsed", state);
        assert_eq!(h.app.error, None);
        assert!(!h.app.model.agents_collapsed);
        assert_eq!((h.tree(), h.app.zoom), (vec!["work".into(), " 2".into(), "1".into()], 2.0));
        assert!(h.app.model.sections[0].collapsed);
        let _other = Outside::new(&h, r#""name":"outside""#);
        h.poll();
        assert_eq!(h.listed(), ["outside"]);
    }

    #[test]
    fn an_agent_in_a_pane_is_not_listed_as_another_one() {
        let mut h = Harness::new("others-own");
        h.run_claude();
        let id = r#""sessionId":"ed5aef47-9f7a-41b7-b774-429fb6d361e3""#;
        let pid = h.app.sessions[&1].foreground_pid().unwrap();
        h.write_session(pid, &format!(r#"{id},"name":"own","kind":"interactive","status":"busy""#));
        h.poll();
        assert_eq!(h.app.model.active_pane().unwrap().status, Some(crate::model::Status::Working));
        assert_eq!(h.others(), [""; 0]);
        // It still runs when it is suspended, but not in another terminal.
        h.app.model.pane_mut(1).unwrap().agent = false;
        let running = process::sessions_in(&h.home.0.join(".claude"));
        assert_eq!(running.len(), 1);
        h.app.find_other_agents(&running, &[], &[]);
        assert_eq!(h.others(), [""; 0]);

        let _same = Outside::new(&h, &format!(r#"{id},"name":"same session""#));
        let _other = Outside::new(&h, r#""name":"other""#);
        h.poll();
        assert_eq!(h.others(), ["other"]);
    }

    #[test]
    fn an_attached_session_is_not_listed_as_another_one() {
        let mut h = Harness::new("others-attached");
        let _first = Outside::new(&h, r#""jobId":"aaaa1111","name":"Fix login","kind":"bg""#);
        let _second = Outside::new(&h, r#""jobId":"bbbb2222","name":"Review","kind":"bg""#);
        h.poll();
        assert_eq!(h.others().len(), 2);

        // A shell takes any arguments, so it can stand in for Claude Code.
        std::os::unix::fs::symlink("/bin/zsh", h.home.0.join("claude")).unwrap();
        let claude = h.home.0.join("claude").display().to_string();
        h.wait_for_shell();
        h.enter(&format!("'{claude}' -c 'sleep 600; :' x attach aaaa1111"));
        h.wait("claude attach started", |app| app.model.active_pane().unwrap().agent);
        assert_eq!(h.others(), ["Review"]);

        // `claude agents` puts the name of the session that the user opened in the title.
        h.press(CMD, Key::T);
        h.wait_for_shell();
        h.enter(&format!("'{claude}' -c 'printf \"\\e]0;Review\\a\"; sleep 600; :' x agents"));
        h.wait("claude agents opened the session", |app| app.model.others.is_empty());
        assert_eq!(h.app.model.agents().count(), 2);
    }

    /// Makes `claude attach` run `script` in the shells.
    fn fake_claude(home: &Home, script: &str) {
        let bin = home.0.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // zsh runs the file named by its first argument, so `claude attach` runs the script `attach`
        // in the current directory. A symlink keeps `claude` as the name of the program.
        std::os::unix::fs::symlink("/bin/zsh", bin.join("claude")).unwrap();
        std::fs::create_dir_all(home.0.join("project")).unwrap();
        std::fs::write(home.0.join("project/attach"), script).unwrap();
    }

    #[test]
    fn a_click_opens_a_background_session_in_one_pane() {
        let mut h = Harness::new("attach");
        fake_claude(&h.home, "echo attached-$1-$((40+2))\nsleep 600\n:\n");
        let cwd = h.home.0.join("project");
        let id = "ed5aef47-9f7a-41b7-b774-429fb6d361e3";
        let mut session = Outside::new(
            &h,
            &format!(
                r#""jobId":"ed5aef47","sessionId":"{id}","name":"Review","kind":"bg","status":"waiting","cwd":"{}""#,
                cwd.display()
            ),
        );
        h.poll();
        assert_eq!(h.others(), ["Review"]);
        h.frame(vec![]);
        h.click_text("Review");
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));
        // Before Claude Code has started.
        h.press(CMD, Key::Num1);
        h.click_text("Review");
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));

        h.wait("claude attach started", |app| app.model.active_pane().unwrap().agent);
        h.wait("it got the ID", |app| screen(app).contains("attached-ed5aef47-42"));
        assert_eq!(screen(&h.app).matches("claude attach").count(), 1, "{}", screen(&h.app));
        h.frame(vec![]);
        assert_eq!(h.others(), [""; 0], "shown only as an agent of ours");
        let pane = h.app.model.active_pane().unwrap();
        assert_eq!((pane.agent_label(), pane.status), ("Review", Some(crate::model::Status::Waiting)));
        assert_eq!((pane.session.as_deref(), pane.cwd.as_ref()), (None, Some(&cwd)));
        assert_eq!(h.listed(), ["Review"]);
        // The process in the pane cannot be read for a moment.
        let running = process::sessions_in(&h.home.0.join(".claude"));
        h.app.find_other_agents(&running, &[], &[]);
        assert_eq!(h.listed(), ["Review"]);
        assert!(h.shows("Review") && h.shows(&format!("Review · {}", t!("agent.waiting"))), "{:?}", h.texts);

        // The list can be older than the pane.
        h.press(CMD, Key::Num1);
        h.app.run(&h.ctx.clone(), Command::Attach("ed5aef47".into()));
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));

        // Nothing resumes it at the next start.
        h.poll();
        assert!(State::capture(&h.app.model, 0.0).tabs[1].panes[0].session.is_none());

        // The first try only asks.
        h.press(CMD, Key::W);
        h.press(CMD, Key::W);
        assert_eq!(h.ids(), [[1]]);
        h.poll();
        assert_eq!(h.others(), ["Review"]);
        assert!(session.0.try_wait().unwrap().is_none(), "it still runs");
    }

    /// Collects the notifications instead of showing them.
    fn fake_center(h: &mut Harness) -> (mpsc::Receiver<Request>, mpsc::Sender<notify::Event>) {
        let (center, requests, events) = Center::fake();
        h.app.notifications = Notifications::new(Some(center));
        // From now on, an agent that is waiting has started to.
        (0..3).for_each(|_| h.poll());
        (requests, events)
    }

    fn shown(agent: Agent, name: &str) -> Request {
        Request::Show { agent, name: name.into() }
    }

    #[test]
    fn notifies_unless_the_user_looks_at_the_agent() {
        let mut h = Harness::new("notify");
        h.run_claude();
        h.rename("tab");
        h.set_own_status("busy");
        let (requests, events) = fake_center(&mut h);
        let sent = || requests.try_iter().collect::<Vec<_>>();

        h.focused = true;
        h.set_own_status("waiting");
        assert_eq!(sent(), [], "its pane is active in the front app");
        h.focused = false;
        h.poll();
        assert_eq!(sent(), [], "it did not start now");

        h.set_own_status("busy");
        h.set_own_status("waiting");
        assert_eq!(sent(), [shown(Agent::Pane(1), "tab")], "cabostty is in the background");
        h.set_own_status("busy");
        assert_eq!(sent(), [Request::Remove(Agent::Pane(1))]);

        // Another tab is active.
        h.focused = true;
        let pid = h.app.sessions[&1].foreground_pid().unwrap();
        h.press(CMD, Key::T);
        h.write_session(pid, r#""sessionId":"ed5aef47-9f7a-41b7-b774-429fb6d361e3","status":"waiting""#);
        h.poll();
        assert_eq!(sent(), [shown(Agent::Pane(1), "tab")]);

        // A click ends what gets the keys in the window.
        h.press(CMD, Key::R);
        h.frame(vec![Event::Text("typed".into())]);
        events.send(notify::Event::Clicked(Agent::Pane(1))).unwrap();
        h.frame(vec![]);
        h.frame(vec![]);
        assert_eq!((h.active(), h.app.rename.is_some()), ((0, 0), false));
        assert_eq!(h.app.model.tabs[1].name.as_deref(), Some("typed"));

        h.kill();
        h.wait("claude stopped", |app| app.model.agents().next().is_none());
        (0..3).for_each(|_| h.poll());
        assert_eq!(sent(), [Request::Remove(Agent::Pane(1))]);
        h.press(CMD, Key::Num2);
        h.app.close(1);
        for agent in [Agent::Pane(1), Agent::Job("aaaa1111".into()), Agent::Job("; rm".into())] {
            events.send(notify::Event::Clicked(agent)).unwrap();
        }
        h.frame(vec![]);
        assert_eq!((h.ids(), h.active(), &h.app.error), (vec![vec![2]], (0, 0), &None), "they are gone");
    }

    #[test]
    fn a_click_on_a_notification_opens_the_background_session() {
        let mut h = Harness::new("notify-background");
        fake_claude(&h.home, "sleep 600\n:\n");
        let (requests, events) = fake_center(&mut h);
        let sent = || requests.try_iter().collect::<Vec<_>>();
        let job = || Agent::Job("aaaa1111".into());
        let cwd = h.home.0.join("project");
        let background = r#""jobId":"aaaa1111","name":"Review","kind":"bg","status":"waiting""#;
        let _background = Outside::new(&h, &format!(r#"{background},"cwd":"{}""#, cwd.display()));
        let _terminal = Outside::new(&h, r#""name":"elsewhere","kind":"interactive","status":"waiting""#);
        h.poll();
        assert_eq!(h.others().len(), 2);
        assert_eq!(sent(), [shown(job(), "Review")], "the other one cannot be opened");

        events.send(notify::Event::Clicked(job())).unwrap();
        h.frame(vec![]);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));
        h.wait("claude attach started", |app| app.model.active_pane().unwrap().agent);
        h.press(CMD, Key::Num1);
        (0..4).for_each(|_| h.poll());
        assert_eq!(sent(), [], "the same agent is still waiting, now in a pane");
        events.send(notify::Event::Clicked(job())).unwrap();
        h.frame(vec![]);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));

        eframe::App::on_exit(&mut h.app);
        assert_eq!(sent(), [Request::Remove(job()), Request::Finish]);
    }

    #[test]
    fn a_restart_does_not_notify_about_agents_that_were_waiting() {
        let mut h = Harness::new("notify-restart");
        let background = r#""jobId":"aaaa1111","name":"Review","kind":"bg","status":"waiting""#;
        let _background = Outside::new(&h, background);
        let (center, requests, _events) = Center::fake();
        h.app.notifications = Notifications::new(Some(center));
        (0..5).for_each(|_| h.poll());
        assert_eq!(h.others(), ["Review"]);
        assert_eq!(requests.try_iter().collect::<Vec<_>>(), []);
    }

    #[test]
    fn the_settings_tell_that_macos_allows_no_notifications() {
        let mut h = Harness::new("notify-denied");
        let (requests, events) = fake_center(&mut h);
        h.press(CMD, Key::Comma);
        h.poll();
        assert_eq!(requests.try_iter().collect::<Vec<_>>(), [Request::CheckPermission]);
        for denied in [true, false] {
            events.send(notify::Event::Denied(denied)).unwrap();
            h.click_text(t!("settings.general"));
            h.frame(vec![]);
            assert_eq!(h.shows(t!("settings.notify_denied")), denied, "{:?}", h.texts);
            assert_eq!(h.shows(t!("settings.notify_note")), !denied);
        }
    }

    #[test]
    fn resuming_types_the_command_once_in_every_tab() {
        let home = Home::new("resume");
        // The shells find this one first, so the real one never starts.
        let claude = home.0.join("bin/claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, "#!/bin/sh\necho resumed-$2\nsleep 600\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(home.0.join(".config/cabostty/config.toml"), "[claude]\nresume = true\n").unwrap();
        let project = home.0.join(".claude/projects/project");
        std::fs::create_dir_all(&project).unwrap();
        let ids = ["ed5aef47-9f7a-41b7-b774-429fb6d361e3", "ed5aef47-9f7a-41b7-b774-429fb6d361e4"];
        let tabs = ids.map(|id| {
            std::fs::write(project.join(format!("{id}.jsonl")), "").unwrap();
            format!(r#"{{"tabs":[{{"cwd":"{}","session":"{id}"}}]}}"#, home.0.display())
        });
        let state = Store::dir_in(&home.0);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("state.json"), format!(r#"{{"workspaces":[{}]}}"#, tabs.join(","))).unwrap();

        let mut h = Harness::start(home);
        assert_eq!(h.ids(), [[1], [2]]);
        for (i, id) in ids.iter().enumerate() {
            let term = i as TermId + 1;
            h.wait("it resumed", |app| text_in(&app.sessions[&term]).contains(&format!("resumed-{id}")));
            let text = text_in(&h.app.sessions[&term]);
            assert_eq!(text.matches("claude --resume").count(), 1, "{text}");
        }
    }

    const SESSION: &str = "ed5aef47-9f7a-41b7-b774-429fb6d361e3";

    impl Home {
        /// Turns resuming on, and makes `claude` in the shells a program that accepts any arguments, writes them
        /// to the file `started`, has the session `SESSION` and runs until it is killed.
        fn with_claude(self) -> Self {
            for dir in ["bin", "lib", ".claude/sessions", ".claude/projects/project"] {
                std::fs::create_dir_all(self.0.join(dir)).unwrap();
            }
            std::fs::write(self.0.join(format!(".claude/projects/project/{SESSION}.jsonl")), "").unwrap();
            std::fs::write(self.0.join(".config/cabostty/config.toml"), "[claude]\nresume = true\n").unwrap();
            // Looks like the npm version, because no system binary accepts any arguments as its own.
            std::os::unix::fs::symlink("/bin/zsh", self.0.join("bin/node")).unwrap();
            let start = "#!/bin/sh\nexec \"$HOME/bin/node\" \"$HOME/lib/claude\" \"$@\"\n";
            std::fs::write(self.0.join("bin/claude"), start).unwrap();
            std::fs::set_permissions(self.0.join("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
            let script = format!(
                "print -rl -- \"$@\" > $HOME/started.tmp; mv $HOME/started.tmp $HOME/started\n\
                 echo '{{\"sessionId\":\"{SESSION}\"}}' > $HOME/.claude/sessions/$$.json\nsleep 600\n:\n"
            );
            std::fs::write(self.0.join("lib/claude"), script).unwrap();
            self
        }
    }

    impl Harness {
        /// Waits until the program of `with_claude` runs in the active pane and its arguments are known.
        /// Returns those, one per line.
        fn started(&mut self) -> String {
            let file = self.home.0.join("started");
            self.wait("claude started", |app| file.exists() && app.model.active_pane().unwrap().args_pid.is_some());
            let args = std::fs::read_to_string(&file).unwrap();
            std::fs::remove_file(file).unwrap();
            args
        }

        fn saved(&self) -> String {
            std::fs::read_to_string(Store::dir_in(&self.home.0).join("state.json")).unwrap()
        }

        fn not_resumed(&self) -> Option<&str> {
            let command = format!("claude --resume {SESSION}");
            self.texts.iter().map(|(text, _)| text.as_str()).find(|text| text.contains(&command))
        }
    }

    #[test]
    fn a_session_is_resumed_with_its_arguments_each_time() {
        let mut h = Harness::start(Home::new("arguments").with_claude());
        h.wait_for_shell();
        let odd = "it's $(touch ran) `touch ran`; touch ran";
        let dir = h.home.first_dir().join(odd);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(h.home.first_dir().join("settings.json"), "{}").unwrap();
        let quoted = crate::args::quote(odd);
        h.enter(&format!("claude --agent=pm --model 'opus[1m]' --settings settings.json --add-dir {quoted} -c secret"));
        h.started();
        let settings = h.home.first_dir().join("settings.json");
        let args =
            format!("--agent=pm\n--model=opus[1m]\n--settings={}\n--add-dir={}\n", settings.display(), dir.display());
        for _ in 0..2 {
            h = h.restart();
            assert!(!h.saved().contains("secret"), "{}", h.saved());
            assert_eq!(h.started(), format!("--resume\n{SESSION}\n{args}"));
            assert!(!h.home.first_dir().join("ran").exists());
            h.frame(vec![]);
            assert_eq!(h.not_resumed(), None);
        }
        // Without one of the directories, it would not be the same.
        std::fs::remove_dir(dir).unwrap();
        let mut h = h.restart();
        h.wait_for_shell();
        h.frame(vec![]);
        assert!(h.not_resumed().is_some() && !h.home.0.join("started").exists());
    }

    #[test]
    fn a_named_session_is_resumed_with_its_name_each_time() {
        let mut h = Harness::start(Home::new("named").with_claude());
        h.wait_for_shell();
        let dir = h.home.first_dir();
        std::fs::create_dir(dir.join("plugin")).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        let name = r#"it's "my" $(touch ran) `touch ran`; \ name"#;
        let quoted = crate::args::quote(name);
        h.enter(&format!("claude --settings settings.json --plugin-dir plugin --agent pm --name {quoted} --continue"));
        let at = dir.display();
        let args = format!("--settings={at}/settings.json\n--plugin-dir={at}/plugin\n--agent=pm\n--name={name}\n");
        assert!(h.started().contains(&format!("--name\n{name}\n")));
        for _ in 0..2 {
            h = h.restart();
            assert_eq!(h.started(), format!("--resume\n{SESSION}\n{args}"));
            assert!(!dir.join("ran").exists());
            h.frame(vec![]);
            assert_eq!(h.not_resumed(), None);
        }
    }

    #[test]
    fn a_session_without_arguments_is_resumed_without_any() {
        let mut h = Harness::start(Home::new("no-arguments").with_claude());
        h.wait_for_shell();
        h.enter("claude 'a prompt'");
        h.started();
        let mut h = h.restart();
        assert!(!h.saved().contains("args") && !h.saved().contains("prompt"), "{}", h.saved());
        assert_eq!(h.started(), format!("--resume\n{SESSION}\n"));
    }

    #[test]
    fn a_session_with_other_arguments_is_not_resumed() {
        for (i, args) in [
            r#"--settings '{"env":{"TOKEN":"secret"}}'"#,
            "--model opus --dangerously-skip-permissions",
            "--unknown=secret",
        ]
        .iter()
        .enumerate()
        {
            let mut h = Harness::start(Home::new(&format!("other-arguments-{i}")).with_claude());
            h.wait_for_shell();
            h.enter(&format!("claude {args}"));
            h.started();
            // The message also shows if the user quits again without resuming it.
            for _ in 0..2 {
                h = h.restart();
                for text in ["secret", "TOKEN", "dangerously", "unknown", "opus"] {
                    assert!(!h.saved().contains(text), "{}", h.saved());
                }
                h.wait_for_shell();
                h.frame(vec![]);
                assert!(h.not_resumed().is_some(), "{args}: {:?}", h.texts);
                assert!(!screen(&h.app).contains("claude") && !h.home.0.join("started").exists());
                assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()));
            }
            if i == 0 {
                let message = h.not_resumed().unwrap().to_owned();
                h.click_text(&message);
                assert_eq!(h.copied, Some(format!("claude --resume {SESSION}")));
            } else {
                h.enter("claude");
                h.started();
            }
            h.frame(vec![]);
            assert_eq!(h.not_resumed(), None);
            h.poll();
            assert_eq!(h.saved().contains(SESSION), i != 0, "dismissed for good");
        }
    }

    #[test]
    fn a_double_click_opens_only_one_session() {
        let mut h = Harness::new("attach-double");
        fake_claude(&h.home, "sleep 600\n:\n");
        let session =
            |job: &str, at: u32| format!(r#""jobId":"{job}","name":"{job}","kind":"bg","startedAt":9999999999999{at}"#);
        let _sessions =
            [("aaaa1111", 1), ("bbbb2222", 2), ("cccc3333", 3)].map(|(job, at)| Outside::new(&h, &session(job, at)));
        h.poll();
        assert_eq!(h.others(), ["aaaa1111", "bbbb2222", "cccc3333"]);
        h.frame(vec![]);
        let row = h.row("cccc3333");
        h.click(row);
        // The new tab moves the list down, so another row is under the pointer now.
        h.frame(vec![]);
        h.click_again(row);
        assert_eq!(h.ids(), [[1], [2]]);
        assert_eq!(h.app.model.attached_to("cccc3333"), Some(2));
    }

    #[test]
    fn a_double_click_on_a_background_session_leaves_our_agents_alone() {
        let mut h = Harness::new("attach-double-own");
        fake_claude(&h.home, "sleep 600\n:\n");
        h.run_claude();
        h.press(CMD, Key::D);
        h.wait_for_shell();
        let _session = Outside::new(&h, r#""jobId":"aaaa1111","name":"Review","kind":"bg""#);
        h.poll();
        // On the heading and on our agent, wherever the list has moved to.
        for on_heading in [false, true] {
            let row = h.row("Review");
            h.click(row);
            h.frame(vec![]);
            let attached = h.app.model.attached_to("aaaa1111");
            assert_eq!(h.app.model.active_term(), attached);
            let heading = h.row(&h.agents_heading());
            let under = if on_heading { heading } else { heading + vec2(0.0, 30.0) };
            h.click_again(under);
            assert_eq!(h.app.model.active_term(), attached);
            assert!(h.app.rename.is_none() && !h.app.model.agents_collapsed);
            // Later clicks work.
            h.click(under);
            assert_eq!(h.app.model.agents_collapsed, on_heading);
            assert_eq!(h.app.model.active_term(), if on_heading { attached } else { Some(1) });
        }
    }

    #[test]
    fn an_id_with_unexpected_characters_is_never_opened() {
        let mut h = Harness::new("attach-id");
        let _session = Outside::new(&h, r#""jobId":"aaaa1111;date","name":"Review","kind":"bg""#);
        h.poll();
        h.frame(vec![]);
        h.click_text("Review");
        h.app.run(&h.ctx.clone(), Command::Attach("aaaa1111;date".into()));
        assert_eq!(h.ids(), [[1]]);
    }

    #[test]
    fn sidebar_opens_a_terminal() {
        let mut h = Harness::new("sidebar-open");
        let plus = h.top_button(Icon::Plus);
        h.click(plus);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2]], (1, 0)));
    }

    #[test]
    fn enter_that_confirms_a_name_does_not_reach_the_terminal() {
        let mut h = Harness::new("enter");
        h.wait_for_shell();
        // The shell runs this line in one piece only if nothing else arrives in the middle.
        h.frame(vec![Event::Text("echo one-$((40+2))".into())]);
        h.rename("name");
        h.enter("-line");
        h.wait("the line ran in one piece", |app| screen(app).contains("one-42-line"));
    }

    #[test]
    fn renaming_ends_when_the_agent_exits() {
        let mut h = Harness::new("rename-agent");
        h.run_claude();
        h.press(SHIFT_CMD, Key::R);
        h.frame(vec![Event::Text("name".into())]);
        assert!(h.app.rename.is_some());
        h.kill();
        h.wait("claude stopped", |app| !app.model.active_pane().unwrap().agent);
        assert!(h.app.rename.is_none());
        assert_eq!(h.app.model.active_pane().unwrap().agent_name, None, "the rename is canceled");

        h.enter("echo typed-$((40+2))");
        h.wait("the terminal gets input", |app| screen(app).contains("typed-42"));
        h.press(CMD, Key::T);
        assert_eq!(h.ids(), [[1], [2]]);
    }

    #[test]
    fn renaming_ends_when_the_last_shell_of_the_tab_exits() {
        let mut h = Harness::new("rename-tab");
        h.press(CMD, Key::T);
        h.wait_for_shell();
        h.press(CMD, Key::R);
        assert!(h.app.rename.is_some());
        h.kill();
        h.wait("the tab closed", |app| app.model.tabs.len() == 1);
        assert!(h.app.rename.is_none());

        h.wait_for_shell();
        h.press(CMD, Key::T);
        assert_eq!(h.ids(), [[1], [3]]);
    }

    #[test]
    fn enter_does_not_reach_the_terminal_when_the_renamed_item_disappears() {
        let mut h = Harness::new("rename-enter");
        h.wait_for_shell();
        h.frame(vec![Event::Text("echo one-$((40+2))".into())]);
        h.press(CMD, Key::T);
        h.press(CMD, Key::R);
        h.app.close(2);
        h.enter("name");
        h.enter("-line");
        h.wait("the line ran in one piece", |app| screen(app).contains("one-42-line"));
    }

    #[test]
    fn closing_a_running_agent_takes_two_tries() {
        let mut h = Harness::new("agent-pane");
        h.press(CMD, Key::T);
        h.run_claude();
        h.press(CMD, Key::W);
        assert_eq!(h.ids(), [[1], [2]], "the first try only asks");

        // Later, it asks again.
        h.app.close_armed.as_mut().unwrap().1 -= Duration::from_secs(3);
        h.press(CMD, Key::W);
        assert_eq!(h.ids(), [[1], [2]], "the first try was too long ago");
        h.press(CMD, Key::W);
        assert_eq!(h.ids(), [[1]]);
    }

    impl Harness {
        /// Clicks × of a tab three times without a pause, and draws what moves under the pointer in between.
        fn triple_click_close(&mut self, label: &str) {
            self.click_close(label);
            for _ in 0..2 {
                self.frame(vec![]);
                let pos = self.ctx.input(|i| i.pointer.latest_pos()).unwrap();
                self.click_again(pos);
            }
            self.frame(vec![]);
        }
    }

    #[test]
    fn a_triple_click_in_the_sidebar_closes_only_one_tab() {
        let mut h = with_bar("sidebar-triple", 5);
        h.triple_click_close("a");
        assert_eq!(h.tree(), ["work", " sub", "  1", "  2", " 4", " 5", "6"], "above another tab");
        // Clicks on different rows need no wait.
        for name in ["c", "b"] {
            let pos = h.row(name);
            h.frame(vec![Event::PointerMoved(pos)]);
            h.click_again(pos2(h.sidebar_right() - 12.0, pos.y));
        }
        assert_eq!(h.tree(), ["work", " sub", "  1", "  2", "6"]);
    }

    #[test]
    fn a_triple_click_on_a_tab_spares_the_section_that_moves_up() {
        let mut h = start_with(
            "sidebar-triple-section",
            r#"{"workspaces":[{"name":"a","tabs":[{}],"section":0},{"name":"b","tabs":[{}],"section":1}],
                "sections":[{"name":"one"},{"name":"two"}],"active":1}"#,
        );
        let a = h.row("a");
        h.triple_click_close("a");
        assert!((h.row("two").y - a.y).abs() < 4.0, "the section moved under the pointer");
        assert_eq!(h.tree(), ["one", "two", " 2"]);
        assert!(!h.app.model.sections[1].collapsed && h.app.rename.is_none());
    }

    #[test]
    fn a_triple_click_on_a_split_tab_spares_the_panes_that_move_up() {
        let mut h = Harness::with_panes("sidebar-triple-panes");
        h.app.model.focus(6);
        h.triple_click_close("t1");
        assert_eq!(h.ids(), [vec![4, 5], vec![6]]);
        assert_eq!(h.app.model.active_term(), Some(6), "the focus stays");
    }

    #[test]
    fn a_fast_double_click_closes_a_tab_with_an_agent_and_no_other() {
        let mut h = with_bar("sidebar-triple-agent", 2);
        h.run_claude();
        h.click_close("a");
        assert_eq!(h.app.close_armed(), Some(Target::Tab(h.app.model.tabs[2].id)));
        let pos = h.ctx.input(|i| i.pointer.latest_pos()).unwrap();
        h.click_again(pos);
        let rest = ["work", " sub", "  1", "  2", " 4", " 5", "6"];
        assert_eq!(h.tree(), rest, "the second click confirms");
        h.frame(vec![]);
        h.click_again(pos);
        assert_eq!(h.tree(), rest, "the third click hits b");
    }

    #[test]
    fn closing_a_tab_with_a_running_agent_takes_two_tries() {
        let mut h = Harness::new("agent-tab");
        h.press(CMD, Key::T);
        h.run_claude();
        h.rename("busy");
        h.click_close("busy");
        assert_eq!(h.ids(), [[1], [2]], "the first try only asks");
        h.click_close("busy");
        assert_eq!(h.ids(), [[1]]);
    }

    impl Harness {
        fn widths(&self) -> Vec<f32> {
            self.app.model.tabs[self.app.model.active].panes.iter().map(|p| p.width).collect()
        }

        /// A point on the divider of two panes. The panes start at the sidebar and end at the window.
        fn divider(&self) -> Pos2 {
            let left = self.ctx.content_rect().right() - self.panes_width();
            let widths = self.widths();
            pos2(left + (self.panes_width() - 5.0) * widths[0] / (widths[0] + widths[1]) + 2.5, 400.0)
        }

        /// Width of all panes together.
        fn panes_width(&self) -> f32 {
            self.ctx.content_rect().right() - self.app.config.style.layout.sidebar_width
        }

        fn hold(&mut self, pos: Pos2) {
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.frame(vec![Event::PointerButton { pos, button, pressed: true, modifiers }]);
        }
    }

    #[test]
    fn dragging_a_divider_changes_the_widths() {
        let mut h = Harness::new("divider-drag");
        h.press(CMD, Key::D);
        h.frame(vec![]);
        assert_eq!(h.widths(), [0.5, 0.5]);
        let (cols, scale) = (h.size(1).cols, h.panes_width() - 5.0);
        let start = h.divider();
        h.frame(vec![Event::PointerMoved(start)]);
        h.hold(start);
        let drag = |h: &mut Harness, x: f32| {
            h.frame(vec![Event::PointerMoved(start + vec2(x, 0.0))]);
            let widths = h.widths();
            assert!((widths[0] + widths[1] - 1.0).abs() < 1e-4, "{widths:?}");
            widths[0] * scale
        };
        let half = scale / 2.0;
        assert!((drag(&mut h, 100.0) - half - 100.0).abs() < 1.0);
        h.frame(vec![]);
        assert!(h.size(1).cols > cols, "the terminals follow");
        // Neither pane gets narrower than the minimum.
        assert!((drag(&mut h, 2000.0) - (scale - 60.0)).abs() < 0.1);
        assert!((drag(&mut h, -2000.0) - 60.0).abs() < 0.1);
        let widths = h.widths();
        h.release(start);
        h.frame(vec![Event::PointerMoved(start)]);
        assert_eq!(h.widths(), widths, "nothing moves after the release");
        assert_eq!(h.active(), (0, 1), "the divider does not select a pane");
    }

    #[test]
    fn a_double_click_on_a_divider_makes_the_widths_equal() {
        let mut h = Harness::new("divider-double-click");
        h.press(CMD, Key::D);
        h.app.model.pane_mut(1).unwrap().width = 0.2;
        h.frame(vec![]);
        let divider = h.divider();
        h.click(divider);
        assert_eq!(h.widths(), [0.2, 0.5], "a single click changes nothing");
        h.click_again(divider);
        assert_eq!(h.widths(), [1.0, 1.0]);
        h.frame(vec![]);
        assert!(h.size(1).cols.abs_diff(h.size(2).cols) <= 1);
    }

    #[test]
    fn a_clicked_pane_gets_the_input_of_the_same_frame() {
        let mut h = Harness::new("pane-click");
        h.wait_for_shell();
        h.press(CMD, Key::D);
        h.frame(vec![]);
        assert_eq!(h.active(), (0, 1));
        let pos = h.divider() - vec2(100.0, 0.0);
        h.frame(vec![Event::PointerMoved(pos)]);
        let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
        h.frame(vec![
            Event::PointerButton { pos, button, pressed: true, modifiers },
            Event::Text("echo clicked-$((40+2))".into()),
            key_event(Modifiers::NONE, Key::Enter),
        ]);
        assert_eq!(h.active(), (0, 0));
        h.release(pos);
        h.wait("the clicked pane ran the line", |app| screen(app).contains("clicked-42"));
    }

    #[test]
    fn dragging_in_another_pane_selects_its_text() {
        let mut h = Harness::new("pane-select");
        // The split resizes the pane. A shell that waits for input then draws its prompt again some time later,
        // which clears a selection that includes the prompt. While a program runs, nothing is drawn.
        h.enter("echo ready-$((40+2)); sleep 600");
        h.wait("the program runs", |app| screen(app).contains("ready-42"));
        h.press(CMD, Key::D);
        h.frame(vec![]);
        // From the padding above the first line to the right end of the pane, near the bottom.
        let end = h.divider() + vec2(-10.0, 250.0);
        let start = pos2(h.app.config.style.layout.sidebar_width + 2.0, 32.0);
        h.frame(vec![Event::PointerMoved(start)]);
        h.hold(start);
        assert_eq!(h.active(), (0, 0));
        h.frame(vec![Event::PointerMoved(end)]);
        h.release(end);
        let selected = |id| h.app.sessions[&id].term.lock().selection_to_string().unwrap_or_default();
        assert!(selected(1).contains("ready-42"), "{:?}", selected(1));
        assert_eq!(selected(2), "");
        assert_eq!(h.widths(), [0.5, 0.5]);
    }

    #[test]
    fn a_click_dismisses_an_error() {
        let mut h = Harness::new("dismiss");
        h.app.error = Some("broken".into());
        h.frame(vec![]);
        h.click_text("broken");
        assert_eq!(h.app.error, None);
        h.frame(vec![]);
        assert!(h.texts.iter().all(|(text, _)| text != "broken"));
    }

    #[test]
    fn restores_the_saved_state() {
        let mut h = Harness::new("restore");
        let sub = h.home.first_dir().join("sub");
        std::fs::create_dir(&sub).unwrap();
        h.wait_for_shell();
        h.rename("left alone");
        h.press(CMD, Key::T);
        h.wait_for_shell();
        h.enter("cd sub");
        h.wait("the directory changed", |app| app.model.active_pane().unwrap().cwd.as_ref() == Some(&sub));
        h.press(CMD, Key::D);
        h.wait_for_shell();
        // Splitting the first pane again gives widths that opening the panes in order does not.
        h.press(CMD, Key::OpenBracket);
        h.press(CMD, Key::D);
        h.wait_for_shell();
        h.rename("split");
        h.press(CMD, Key::T);
        h.wait_for_shell();
        h.press(CMD, Key::Num2);
        h.press(CMD, Key::Plus);

        let before = State::capture(&h.app.model, h.app.zoom);
        let saved = &before.tabs;
        assert_eq!(
            saved.iter().map(|t| t.name.as_deref()).collect::<Vec<_>>(),
            [Some("left alone"), Some("split"), None]
        );
        assert_eq!(saved[1].panes.iter().map(|p| p.width).collect::<Vec<_>>(), [0.25, 0.25, 0.5]);
        assert!(saved[1].panes.iter().all(|p| p.cwd.as_ref() == Some(&sub)));
        assert_eq!((before.active, saved[1].active, before.zoom), (1, 1, 1.0));

        let h = h.restart();
        assert_eq!(State::capture(&h.app.model, h.app.zoom), before);
        assert_eq!(h.app.sessions.len(), 5);
        assert_eq!(h.app.error, None);
    }

    #[test]
    fn a_second_instance_neither_restores_nor_saves() {
        let mut first = Harness::new("second");
        first.rename("first");
        first.poll();
        let file = Store::dir_in(&first.home.0).join("state.json");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("first"));

        let ctx = egui::Context::default();
        let paths = Paths { home: Some(first.home.0.clone()), claude: None, shell: Some(first.home.shell()) };
        let mut second = App::start(&ctx, paths);
        assert!(first.app.storage.owned() && !second.storage.owned());
        assert_eq!(second.model.tabs.iter().map(|t| t.name.as_deref()).collect::<Vec<_>>(), [None]);
        second.zoom_by(1.0);
        second.save();
        assert_eq!(second.error, None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    }

    impl Harness {
        /// The tree in the sidebar, with one space per level. Tabs show the ID of their first terminal.
        fn tree(&self) -> Vec<String> {
            let text = |item| match item {
                Item::Section(section) => section.name.clone(),
                Item::Tab(_, tab) => tab.panes[0].id.to_string(),
            };
            self.app.model.tree().into_iter().map(|(depth, item)| " ".repeat(depth) + &text(item)).collect()
        }

        /// Clicks a button of a section, counted from the right.
        fn click_section_button(&mut self, name: &str, slot: u8) {
            let y = self.row(name).y;
            let right = self.sidebar_right();
            self.click(pos2(right - 12.0 - 18.0 * f32::from(slot), y));
            self.frame(vec![]);
        }

        /// Right end of the rows in the sidebar, which has a margin.
        fn sidebar_right(&self) -> f32 {
            self.app.config.style.layout.sidebar_width - 8.0
        }

        /// Adds an outermost section with the button at the top.
        fn new_section(&mut self) {
            let button = self.top_button(Icon::FolderPlus);
            self.click(button);
            self.frame(vec![]);
        }

        fn escape(&mut self) {
            self.press(Modifiers::NONE, Key::Escape);
            assert!(self.app.rename.is_none());
        }
    }

    #[test]
    fn sections_are_created_and_named_in_the_sidebar() {
        let mut h = Harness::new("sections");
        h.new_section();
        assert!(h.app.rename.is_some(), "a new section starts with its name being edited");
        h.enter("work");
        assert_eq!((h.tree(), h.app.rename.is_some()), (vec!["work".into(), "1".into()], false));

        h.click_section_button("work", 2);
        assert!(h.app.rename.is_some());
        h.frame(vec![Event::Text("typed".into())]);
        h.escape();
        let default = t!("sidebar.new_section");
        assert_eq!(h.tree(), ["work".into(), format!(" {default}"), "1".into()], "Escape keeps the default name");

        let row = h.row(default);
        h.click(row);
        assert!(h.app.rename.is_none());
        h.click_again(row);
        assert!(h.app.rename.is_some(), "a double click starts renaming");
        h.frame(vec![]);
        h.enter("api");
        assert_eq!(h.tree(), ["work", " api", "1"]);

        let row = h.row("work");
        h.click(row);
        h.click_again(row);
        h.frame(vec![]);
        h.frame(vec![key_event(Modifiers::NONE, Key::Backspace)]);
        h.press(Modifiers::NONE, Key::Enter);
        assert!(h.app.rename.is_none());
        assert_eq!(h.tree(), ["work", " api", "1"], "an empty name keeps the previous one");
    }

    #[test]
    fn new_tabs_go_to_the_section_they_are_opened_from() {
        let mut h = Harness::new("section-tabs");
        h.new_section();
        h.enter("work");
        h.click_section_button("work", 2);
        h.enter("api");
        h.click_section_button("api", 1);
        assert_eq!((h.tree(), h.active()), (vec!["work".into(), " api".into(), "  2".into(), "1".into()], (0, 0)));
        h.press(CMD, Key::T);
        assert_eq!(h.tree(), ["work", " api", "  2", "  3", "1"], "in the section of the active tab");
        h.click_section_button("work", 1);
        let plus = h.top_button(Icon::Plus);
        h.click(plus);
        assert_eq!(h.tree(), ["work", " api", "  2", "  3", " 4", "1", "5"], "the button at the top");
        h.press(CMD, Key::T);
        assert_eq!(h.tree(), ["work", " api", "  2", "  3", " 4", "1", "5", "6"], "outside, like the active tab");

        // The shortcuts follow the order shown.
        for (modifiers, key, id) in [
            (CMD, Key::Num1, 2),
            (SHIFT_CMD, Key::CloseBracket, 3),
            (SHIFT_CMD, Key::CloseBracket, 4),
            (SHIFT_CMD, Key::CloseBracket, 1),
            (SHIFT_CMD, Key::OpenBracket, 4),
            (CMD, Key::Num5, 5),
            (SHIFT_CMD, Key::CloseBracket, 6),
            (SHIFT_CMD, Key::CloseBracket, 2),
        ] {
            h.press(modifiers, key);
            assert_eq!(h.app.model.active_term(), Some(id), "after {modifiers:?} {key:?}");
        }
    }

    #[test]
    fn new_tabs_open_in_the_configured_directory() {
        let mut h = Harness::new("new-tab-dir");
        h.new_section();
        h.enter("work");
        h.click_section_button("work", 1);
        let first = h.app.model.active_term().unwrap();
        h.press(CMD, Key::T);
        h.app.model.focus(first);
        h.wait_for_shell();
        h.enter("cd /usr/share");
        let (current, workspace) = (PathBuf::from("/usr/share"), h.home.first_dir());
        h.wait("the directory changed", |app| app.active_cwd().as_ref() == Some(&current));

        // Changes of the file apply to the next tab.
        for (value, expected) in [("current", &current), ("workspace", &workspace)] {
            h.home.configure(&format!("[general]\nnew_tab_directory = \"{value}\""));
            h.poll();
            assert_eq!(h.app.config.error, None);
            type Open = fn(&mut Harness);
            let ways: [(&str, Open); 4] = [
                ("the shortcut", |h| h.press(CMD, Key::T)),
                ("the sidebar", |h| {
                    let plus = h.top_button(Icon::Plus);
                    h.click(plus);
                }),
                ("the section", |h| h.click_section_button("work", 1)),
                ("the row of tabs", |h| {
                    let plus = h.bar_plus(2);
                    h.click(plus);
                }),
            ];
            for (way, open) in ways {
                let tabs = h.ids().len();
                open(&mut h);
                assert_eq!((h.ids().len(), h.active_dir()), (tabs + 1, &**expected), "{value}: {way}");
                // The shell really starts there.
                h.wait("the shell started", |app| app.active_cwd().as_ref() == Some(expected));
                h.press(CMD, Key::W);
                h.app.model.focus(first);
                h.frame(vec![]);
            }
            h.press(CMD, Key::D);
            assert_eq!(h.active_dir(), current, "{value}: ⌘D");
            h.press(CMD, Key::W);
            h.app.model.focus(first);
            let started = std::rc::Rc::new(std::cell::RefCell::new(None));
            let start = started.clone();
            h.app.directory_dialog = Box::new(move |dir| {
                *start.borrow_mut() = dir;
                None
            });
            h.app.run(&h.ctx.clone(), Command::ChooseDirectory(Destination::WithActive));
            assert_eq!(started.borrow().as_ref(), Some(&current), "{value}: the dialog");
        }

        // A mistake is shown and changes nothing.
        h.home.configure("[general]\nnew_tab_directory = \"elsewhere\"");
        h.poll();
        assert!(h.app.config.error.as_ref().is_some_and(|e| e.contains("elsewhere")), "{:?}", h.app.config.error);
        h.press(CMD, Key::T);
        assert_eq!(h.active_dir(), workspace);
    }

    #[test]
    fn the_workspace_is_created_again() {
        let home = Home::new("workspace");
        home.configure("[general]\nnew_tab_directory = \"current\"");
        let mut h = Harness::start(home);
        let workspace = h.home.first_dir();
        assert_eq!(h.active_dir(), workspace, "nothing is open at the start");
        h.home.configure("");
        h.poll();
        std::fs::remove_dir(&workspace).unwrap();
        h.press(CMD, Key::T);
        assert!(workspace.is_dir());
        assert_eq!(h.active_dir(), workspace);

        // A file is in the way.
        std::fs::remove_dir(&workspace).unwrap();
        std::fs::write(&workspace, "").unwrap();
        h.press(CMD, Key::T);
        assert_eq!(h.active_dir(), h.home.0);
    }

    #[test]
    fn restores_sections() {
        let mut h = Harness::new("restore-sections");
        h.new_section();
        h.enter("work");
        h.click_section_button("work", 2);
        h.enter("api");
        h.new_section();
        h.enter("empty");
        h.click_section_button("api", 1);
        h.press(CMD, Key::D);
        h.click_section_button("work", 1);
        assert_eq!(h.tree(), ["work", " api", "  2", " 4", "empty", "1"]);
        let before = State::capture(&h.app.model, 0.0);
        let mut h = h.restart();
        let after = State::capture(&h.app.model, 0.0);
        assert_eq!((&after.sections, after.active), (&before.sections, before.active));
        assert_eq!(h.tree(), ["work", " api", "  1", " 3", "empty", "4"]);
        assert_eq!(h.ids(), [vec![1, 2], vec![3], vec![4]]);

        // Closing the last tab quits, but the sections stay.
        for _ in 0..4 {
            h.press(CMD, Key::W);
        }
        h.frame(vec![]);
        assert!(h.closing);
        let h = h.restart();
        assert_eq!(h.tree(), ["work", " api", "empty", "1"]);
        assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()));
    }

    impl Harness {
        /// The names of the sections and tabs that show in the sidebar, from top to bottom.
        fn shown(&mut self) -> Vec<String> {
            self.frame(vec![]);
            let items = self.app.model.visible_tree().into_iter();
            let names = items.map(|(_, item)| match item {
                Item::Section(section) => section.name.clone(),
                Item::Tab(_, tab) => tab.label().to_owned(),
            });
            let names: Vec<_> = names.collect();
            for name in &names {
                self.row(name);
            }
            names
        }

        /// Whether the row of this section or tab is highlighted while the pointer is elsewhere.
        fn highlighted(&mut self, name: &str) -> bool {
            self.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
            let row = self.row(name);
            self.fills.iter().any(|r| r.contains(row) && (20.0..24.0).contains(&r.height()))
        }
    }

    /// `outer` holds the section `inner` with the tab `t1`, and the tab `t2`. `t3` is outside.
    fn nested(test: &str, active: usize) -> Harness {
        let tab = |name: &str, section: &str| format!(r#"{{"name":"{name}","tabs":[{{}}]{section}}}"#);
        let tabs = [tab("t1", r#","section":1"#), tab("t2", r#","section":0"#), tab("t3", "")].join(",");
        // Without `collapsed`, as written by older versions.
        let sections = r#"{"name":"outer","parent":null},{"name":"inner","parent":0}"#;
        start_with(test, &format!(r#"{{"workspaces":[{tabs}],"sections":[{sections}],"active":{active}}}"#))
    }

    #[test]
    fn a_click_collapses_a_section_until_the_next_one() {
        let mut h = nested("collapse", 0);
        assert_eq!(h.shown(), ["outer", "inner", "t1", "t2", "t3"], "expanded by default");
        assert!(h.highlighted("t1") && !h.highlighted("inner") && !h.highlighted("outer"));
        let inner = h.row("inner");
        h.click(inner);
        assert_eq!(h.shown(), ["outer", "inner", "t2", "t3"]);
        assert!(h.highlighted("inner") && !h.highlighted("outer"));
        let outer = h.row("outer");
        h.click(outer);
        assert_eq!(h.shown(), ["outer", "t3"]);
        assert!(h.highlighted("outer"), "the outermost collapsed one");

        // The shortcuts count the hidden tabs.
        for (modifiers, key, id) in [
            (CMD, Key::Num2, 2),
            (SHIFT_CMD, Key::OpenBracket, 1),
            (SHIFT_CMD, Key::OpenBracket, 3),
            (CMD, Key::Num1, 1),
        ] {
            h.press(modifiers, key);
            assert_eq!(h.app.model.active_term(), Some(id), "after {modifiers:?} {key:?}");
            assert_eq!((h.highlighted("outer"), h.highlighted("t3")), (id != 3, id == 3));
        }

        let mut h = h.restart();
        assert_eq!(h.shown(), ["outer", "t3"]);
        let outer = h.row("outer");
        h.click(outer);
        assert_eq!(h.shown(), ["outer", "inner", "t2", "t3"], "the inner one is still collapsed");
        let inner = h.row("inner");
        h.click(inner);
        let mut h = h.restart();
        assert_eq!(h.shown(), ["outer", "inner", "t1", "t2", "t3"]);
    }

    #[test]
    fn a_double_click_leaves_a_section_as_it_was() {
        let mut h = nested("collapse-rename", 0);
        for collapsed in [false, true] {
            let outer = h.row("outer");
            if collapsed {
                h.click(outer);
            }
            h.click(outer);
            assert_ne!(h.app.model.sections[0].collapsed, collapsed);
            h.click_again(outer);
            assert_eq!((h.app.rename.is_some(), h.app.model.sections[0].collapsed), (true, collapsed));
            h.frame(vec![]);
            h.enter("outer");
            assert_eq!(h.app.model.sections[0].collapsed, collapsed);
        }
    }

    #[test]
    fn a_double_click_at_the_end_of_a_long_list_hits_the_same_section() {
        let tabs = [r#"{"tabs":[{}],"section":40}"#; 8].join(",");
        let sections: Vec<_> = (0..41).map(|i| format!(r#"{{"name":"s{i}"}}"#)).collect();
        let state = format!(r#"{{"workspaces":[{tabs}],"sections":[{}]}}"#, sections.join(","));
        let mut h = start_with("long-list", &state);
        h.frame(vec![Event::PointerMoved(pos2(50.0, 400.0))]);
        let (unit, delta) = (egui::MouseWheelUnit::Point, vec2(0.0, -5000.0));
        let (phase, source) = (egui::TouchPhase::Move, egui::MouseWheelSource::Unknown);
        h.frame(vec![Event::MouseWheel { unit, delta, phase, source, modifiers: Modifiers::NONE }]);
        for _ in 0..60 {
            h.frame(vec![]);
        }
        let last = h.row("s40");
        h.click(last);
        assert!(h.app.model.sections[40].collapsed);
        // The list would scroll a few frames later.
        for _ in 0..6 {
            h.frame(vec![]);
        }
        h.click_again(last);
        assert_eq!(h.app.rename.as_ref().map(Rename::target), Some(Target::Section(41)));
        assert!(h.app.model.sections.iter().all(|s| !s.collapsed));
    }

    #[test]
    fn renaming_shows_what_is_hidden() {
        let mut h = nested("collapse-reveal", 0);
        for name in ["inner", "outer"] {
            let row = h.row(name);
            h.click(row);
        }
        h.press(CMD, Key::R);
        h.enter("renamed");
        assert_eq!(h.shown(), ["outer", "inner", "renamed", "t2", "t3"]);

        let outer = h.row("outer");
        h.click(outer);
        h.click_section_button("outer", 2);
        h.enter("new");
        assert_eq!(h.shown(), ["outer", "inner", "renamed", "new", "t2", "t3"]);
    }

    #[test]
    fn deleting_a_section_keeps_what_is_in_it() {
        let mut h = nested("delete-section", 1);
        let pids = |h: &Harness| h.ids().concat().iter().map(|id| h.app.sessions[id].tty).collect::<Vec<_>>();
        let before = (h.ids(), pids(&h));
        h.click_close("outer");
        assert_eq!(h.tree(), ["inner", " 1", "2", "3"]);
        assert_eq!((h.ids(), pids(&h)), before);
        assert_eq!(h.app.model.active_term(), Some(2));
        assert_eq!(h.app.close_armed(), None);

        // The first tab moves under the pointer, but the second click of a double click does not close it.
        h.click_close("inner");
        assert_eq!(h.tree(), ["1", "2", "3"]);
        let under = h.row("t1");
        h.click_again(pos2(h.sidebar_right() - 12.0, under.y));
        assert_eq!((h.tree(), h.app.sessions.len()), (vec!["1".into(), "2".into(), "3".into()], 3));
        h.click_close("t1");
        assert_eq!(h.tree(), ["2", "3"], "a later click closes it");
        let h = h.restart();
        assert_eq!(h.tree(), ["1", "2"]);
    }

    impl Harness {
        /// Presses the button on a row and moves the pointer to `to`, without releasing it.
        fn drag(&mut self, name: &str, to: Pos2) {
            let from = self.row(name);
            // Too late to be a double click with the one before.
            self.time += 1.0;
            self.frame(vec![Event::PointerMoved(from)]);
            self.hold(from);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![]);
        }

        fn drag_and_drop(&mut self, name: &str, to: Pos2) {
            self.drag(name, to);
            assert_eq!(self.hints.len(), 1, "it shows where {name} will go");
            self.release(to);
            self.frame(vec![]);
            assert!(self.hints.is_empty() && !self.dragging());
        }

        fn dragging(&self) -> bool {
            egui::DragAndDrop::has_any_payload(&self.ctx)
        }

        /// The upper or lower end of a row.
        fn edge(&mut self, name: &str, side: f32) -> Pos2 {
            self.row(name) + vec2(0.0, 9.0 * side)
        }

        fn shells(&self) -> Vec<(TermId, Option<u32>)> {
            let mut shells: Vec<_> = self.app.sessions.iter().map(|(&id, s)| (id, s.tty)).collect();
            shells.sort();
            shells
        }
    }

    const BELOW: Pos2 = pos2(100.0, 600.0);

    #[test]
    fn dragging_moves_tabs() {
        let mut h = nested("drag-tab", 1);
        let shells = h.shells();
        let check = |h: &mut Harness, expected: &[&str]| {
            assert_eq!(h.tree(), expected);
            assert_eq!((h.app.model.active_term(), h.shells()), (Some(2), shells.clone()));
            assert!(h.app.rename.is_none() && h.app.model.sections.iter().all(|s| !s.collapsed));
        };
        check(&mut h, &["outer", " inner", "  1", " 2", "3"]);
        let to = h.row("inner");
        h.drag_and_drop("t3", to);
        check(&mut h, &["outer", " inner", "  1", "  3", " 2"]);
        let to = h.edge("t1", -1.0);
        h.drag_and_drop("t3", to);
        check(&mut h, &["outer", " inner", "  3", "  1", " 2"]);
        let to = h.edge("t1", 1.0);
        h.drag_and_drop("t3", to);
        check(&mut h, &["outer", " inner", "  1", "  3", " 2"]);
        // The active tab, and to where it is already.
        let to = h.edge("t3", 1.0);
        h.drag_and_drop("t2", to);
        check(&mut h, &["outer", " inner", "  1", "  3", "  2"]);
        h.drag_and_drop("t2", to);
        check(&mut h, &["outer", " inner", "  1", "  3", "  2"]);
        h.drag_and_drop("t1", BELOW);
        h.drag_and_drop("t2", BELOW);
        check(&mut h, &["outer", " inner", "  3", "1", "2"]);

        let mut h = h.restart();
        assert_eq!(h.shown(), ["outer", "inner", "t3", "t1", "t2"]);
        assert_eq!(h.app.model.tabs[h.app.model.active].label(), "t2");
    }

    #[test]
    fn dragging_moves_sections() {
        let mut h = nested("drag-section", 0);
        h.new_section();
        h.enter("other");
        let shells = h.shells();
        assert_eq!(h.tree(), ["outer", " inner", "  1", " 2", "other", "3"]);
        // Into itself, into what it contains, and onto a tab.
        for to in ["outer", "inner", "t1", "t3"] {
            let to = h.row(to) + vec2(20.0, 0.0);
            h.drag("outer", to);
            assert!(h.dragging() && h.hints.is_empty());
            h.release(to);
            assert_eq!(h.tree(), ["outer", " inner", "  1", " 2", "other", "3"]);
        }
        let to = h.edge("outer", -1.0);
        h.drag_and_drop("other", to);
        assert_eq!(h.tree(), ["other", "outer", " inner", "  1", " 2", "3"]);
        let to = h.row("other");
        h.drag_and_drop("inner", to);
        assert_eq!(h.tree(), ["other", " inner", "  1", "outer", " 2", "3"]);
        // Between a section and the first one in it.
        let to = h.edge("other", 1.0);
        h.drag_and_drop("outer", to);
        assert_eq!(h.tree(), ["other", " outer", "  2", " inner", "  1", "3"]);
        h.drag_and_drop("outer", BELOW);
        assert_eq!(h.tree(), ["other", " inner", "  1", "outer", " 2", "3"]);
        // A collapsed section takes what it hides along.
        let inner = h.row("inner");
        h.click(inner);
        let to = h.edge("outer", -1.0);
        h.drag_and_drop("inner", to);
        assert_eq!(h.tree(), ["other", "inner", " 1", "outer", " 2", "3"]);
        let to = h.edge("inner", 1.0);
        h.drag_and_drop("other", to);
        assert_eq!(h.tree(), ["inner", " 1", "other", "outer", " 2", "3"]);
        assert_eq!((h.app.model.active_term(), h.shells()), (Some(1), shells));

        let mut h = h.restart();
        assert_eq!(h.shown(), ["inner", "other", "outer", "t2", "t3"]);
        assert_eq!(h.tree(), ["inner", " 1", "other", "outer", " 2", "3"]);
    }

    #[test]
    fn a_drag_can_be_canceled() {
        let mut h = nested("drag-cancel", 0);
        h.wait_for_shell();
        // What `cat` shows for Escape, if it reached the terminal.
        h.enter("cat -v");
        let tree = h.tree();
        let to = h.row("inner");
        h.drag("t3", to);
        assert!(h.dragging());
        h.press(Modifiers::NONE, Key::Escape);
        assert!(!h.dragging() && h.hints.is_empty());
        // The button is still down.
        h.frame(vec![Event::PointerMoved(to + vec2(3.0, 0.0))]);
        assert!(!h.dragging() && h.hints.is_empty());
        h.release(to);
        assert_eq!((h.tree(), h.active()), (tree.clone(), (0, 0)));
        h.enter("typed");
        h.wait("the text arrives", |app| screen(app).contains("typed"));
        assert!(!screen(&h.app).contains("^["), "Escape must not reach the terminal");

        // Outside the list.
        let to = pos2(800.0, 400.0);
        h.drag("t3", to);
        assert!(h.dragging() && h.hints.is_empty());
        h.release(to);
        assert_eq!((h.tree(), h.dragging()), (tree.clone(), false));

        // The buttons on a row do not move it.
        let row = h.row("t3");
        h.frame(vec![Event::PointerMoved(row)]);
        let cross = pos2(h.sidebar_right() - 12.0, row.y);
        h.time += 1.0;
        h.frame(vec![Event::PointerMoved(cross)]);
        h.hold(cross);
        let to = h.row("inner");
        h.frame(vec![Event::PointerMoved(to)]);
        assert!(!h.dragging());
        h.release(to);
        assert_eq!(h.tree(), tree);
    }

    #[test]
    fn a_drag_ends_when_its_tab_disappears() {
        let mut h = nested("drag-exit", 2);
        h.wait_for_shell();
        let to = h.row("inner");
        h.drag("t3", to);
        assert!(h.dragging());
        h.enter("exit");
        h.wait("the tab closed", |app| app.model.tabs.len() == 2);
        assert!(!h.dragging() && h.hints.is_empty());
        h.release(to);
        h.frame(vec![]);
        assert_eq!(h.tree(), ["outer", " inner", "  1", " 2"]);
        assert_eq!(h.app.error, None);
    }

    #[test]
    fn a_drag_continues_when_another_tab_disappears() {
        let mut h = nested("drag-other-exit", 0);
        h.wait_for_shell();
        h.drag("t3", BELOW);
        h.enter("exit");
        h.wait("the tab closed", |app| app.model.tabs.len() == 2);
        assert!(h.dragging());
        let to = h.row("inner");
        h.frame(vec![Event::PointerMoved(to)]);
        h.release(to);
        assert_eq!(h.tree(), ["outer", " inner", "  3", " 2"]);
    }

    impl Harness {
        /// Sets the title of a terminal, as a program in it would.
        fn set_title(&mut self, id: TermId, title: &str) {
            self.app.sessions[&id].write(format!("printf '\\e]0;{title}\\a'\r").into_bytes());
            self.wait("the title arrives", |app| {
                app.model.tabs.iter().flat_map(|tab| &tab.panes).any(|pane| pane.id == id && pane.title == title)
            });
        }

        /// The tab `t1` in the section `work` with the panes `p1` to `p3`, and outside it `t2` with `p4` and `p5`,
        /// and `t3` with one pane. The number is the ID of the terminal.
        fn with_panes(test: &str) -> Self {
            let tabs = [
                r#"{"name":"t1","tabs":[{"width":0.5},{"width":0.25},{"width":0.25}],"section":0}"#,
                r#"{"name":"t2","tabs":[{"width":3},{"width":1}]}"#,
                r#"{"name":"t3","tabs":[{}]}"#,
            ];
            let mut h = start_with(
                test,
                &format!(r#"{{"workspaces":[{}],"sections":[{{"name":"work"}}],"active":0}}"#, tabs.join(",")),
            );
            for id in 1..=6 {
                h.set_title(id, &format!("p{id}"));
            }
            h
        }
    }

    /// Everything in a terminal, with the scrollback.
    fn all_text_in(session: &Session) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::Point;
        let term = session.term.lock();
        let end = Point::new(term.bottommost_line(), term.last_column());
        term.bounds_to_string(Point::new(term.topmost_line(), alacritty_terminal::index::Column(0)), end)
    }

    #[test]
    fn the_sidebar_lists_the_panes_of_a_split_tab() {
        let mut h = Harness::new("list-panes");
        h.wait_for_shell();
        h.rename("tab");
        let below_tab = |h: &mut Harness| {
            let tab = h.row("tab");
            let rows = h.texts.iter().filter(|(_, r)| r.right() < 220.0 && r.top() > tab.y + 9.0);
            rows.map(|(text, _)| text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(below_tab(&mut h), [""; 0], "a single pane is not listed");
        h.press(CMD, Key::D);
        h.wait_for_shell();
        assert_eq!(below_tab(&mut h), ["ws", "ws"], "the directory stands in for the title");
        h.set_title(1, "left");
        assert_eq!(below_tab(&mut h), ["left", "ws"]);

        let row = h.row("left");
        h.click(row);
        assert_eq!(h.active(), (0, 0));
        h.press(CMD, Key::T);
        let row = h.row("ws");
        h.click(row);
        assert_eq!(h.app.model.active_term(), Some(2), "in another tab");
    }

    #[test]
    fn dragging_moves_panes() {
        let mut h = Harness::with_panes("drag-pane");
        let shells = h.shells();
        let check = |h: &mut Harness, ids: &[&[TermId]], active: TermId| {
            assert_eq!(h.ids(), ids);
            assert_eq!((h.app.model.active_term(), h.shells()), (Some(active), shells.clone()));
            assert!(h.app.rename.is_none());
        };
        h.app.model.focus(1);
        h.frame(vec![]);
        let half = h.size(1).cols;

        // The rest fills the old tab.
        let to = h.row("t2");
        h.drag_and_drop("p2", to);
        check(&mut h, &[&[1, 3], &[4, 5, 2], &[6]], 1);
        assert!(h.size(1).cols > half + 5 && h.size(1).cols.abs_diff(h.size(3).cols * 2) <= 4);
        assert_eq!(h.app.model.tabs[1].panes[2].width, 2.0);

        // The active one keeps the focus. A row below a tab stands for the tab.
        let to = h.row("p4");
        h.drag_and_drop("p1", to);
        check(&mut h, &[&[3], &[4, 5, 2, 1], &[6]], 1);
        h.enter("echo typed-$((40+2))");
        h.wait("the moved terminal gets the input", |app| text_in(&app.sessions[&1]).contains("typed-42"));

        // Onto a section and onto the empty space.
        let to = h.row("work");
        h.drag_and_drop("p1", to);
        check(&mut h, &[&[3], &[1], &[4, 5, 2], &[6]], 1);
        assert_eq!(h.app.model.tabs[1].section, h.app.model.tabs[0].section);
        let cwd = h.app.model.active_pane().unwrap().cwd.clone().unwrap();
        assert_eq!(h.app.model.tabs[1].label(), process::auto_name(&cwd));
        h.drag_and_drop("p4", BELOW);
        check(&mut h, &[&[3], &[1], &[5, 2], &[6], &[4]], 1);
        assert_eq!(h.tree(), ["work", " 3", " 1", "5", "6", "4"]);

        let before = State::capture(&h.app.model, 0.0);
        let h = h.restart();
        assert_eq!(State::capture(&h.app.model, 0.0), before);
        assert_eq!(h.tree(), ["work", " 1", " 2", "3", "5", "6"]);
    }

    #[test]
    fn a_moved_pane_keeps_its_terminal_and_agent() {
        let mut h = Harness::new("drag-agent");
        h.rename("target");
        h.press(CMD, Key::T);
        h.rename("source");
        h.press(CMD, Key::D);
        h.wait_for_shell();
        h.enter("seq -f line-%g 300");
        h.wait("the output arrives", |app| screen(app).contains("line-300"));
        h.run_claude();
        let id = "ed5aef47-9f7a-41b7-b774-429fb6d361e3";
        let pid = h.app.sessions[&3].foreground_pid().unwrap();
        h.write_session(pid, &format!(r#""sessionId":"{id}","kind":"interactive","status":"busy""#));
        h.press(SHIFT_CMD, Key::R);
        h.enter("helper");
        h.poll();

        let label = format!("helper · {}", t!("agent.working"));
        // Between the edges, where a tab with one pane would go inside as well.
        let to = h.row("target");
        h.drag_and_drop(&label, to);
        h.poll();
        assert_eq!((h.ids(), h.active()), (vec![vec![1, 3], vec![2]], (0, 1)));
        let pane = h.app.model.active_pane().unwrap();
        assert_eq!((pane.agent_name.as_deref(), pane.session.as_deref()), (Some("helper"), Some(id)));
        assert!(pane.agent && pane.status == Some(crate::model::Status::Working));
        assert_eq!(h.app.sessions[&3].foreground_pid(), Some(pid));
        let text = all_text_in(&h.app.sessions[&3]);
        assert!(text.contains("line-1\n") && text.contains("line-300\n"), "{text}");
        assert!(screen(&h.app).contains("600"), "the command of the agent still shows");

        // An agent shows below its tab even if it is alone there.
        h.drag_and_drop(&label, BELOW);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2], vec![3]], (2, 0)));
        let to = h.row("source");
        h.drag_and_drop(&label, to);
        assert_eq!((h.ids(), h.active()), (vec![vec![1], vec![2, 3]], (1, 1)));
    }

    #[test]
    fn dropping_a_tab_with_one_pane_on_another_joins_them() {
        let mut h = Harness::with_panes("drag-join");
        let shells = h.shells();
        // Near the ends, the order changes. The lower one is below the panes.
        let to = h.edge("t2", -1.0);
        h.drag_and_drop("t3", to);
        assert_eq!(h.ids(), [vec![1, 2, 3], vec![6], vec![4, 5]]);
        let to = h.edge("p5", 1.0);
        h.drag_and_drop("t3", to);
        assert_eq!(h.ids(), [vec![1, 2, 3], vec![4, 5], vec![6]]);
        // A tab with more panes never joins another one.
        for (to, expected) in [("t1", [4, 1, 6]), ("p3", [1, 4, 6])] {
            let to = h.row(to);
            h.drag_and_drop("t2", to);
            assert_eq!(h.ids().iter().map(|panes| panes[0]).collect::<Vec<_>>(), expected);
        }

        let to = h.row("t1");
        h.drag_and_drop("t3", to);
        assert_eq!(h.ids(), [vec![1, 2, 3, 6], vec![4, 5]]);
        assert_eq!(
            (h.app.model.active_term(), h.shells()),
            (h.app.model.tabs[0].panes.get(h.active().1).map(|p| p.id), shells)
        );
        assert!((h.widths()[3] - 1.0 / 3.0).abs() < 0.001);
        // It is listed now.
        h.row("p6");
    }

    #[test]
    fn a_pane_can_only_be_dropped_elsewhere() {
        let mut h = Harness::with_panes("drag-pane-cancel");
        let ids = h.ids();
        // Its own tab, and outside the list.
        for to in [h.row("t1"), h.row("p3"), h.row("p1"), pos2(800.0, 400.0)] {
            h.drag("p1", to + vec2(8.0, 0.0));
            assert!(h.dragging() && h.hints.is_empty());
            h.release(to);
            h.frame(vec![]);
            assert_eq!((h.ids(), h.dragging()), (ids.clone(), false));
        }
        let to = h.row("t2");
        h.drag("p1", to);
        h.press(Modifiers::NONE, Key::Escape);
        h.release(to);
        assert_eq!(h.ids(), ids);

        // Its shell exits.
        h.drag("p1", to);
        h.app.sessions[&1].write(b"exit\r".to_vec());
        h.wait("the pane closed", |app| app.sessions.len() == 5);
        assert!(!h.dragging() && h.hints.is_empty());
        h.release(to);
        h.frame(vec![]);
        assert_eq!(h.ids(), [vec![2, 3], vec![4, 5], vec![6]]);
    }

    #[test]
    fn dragging_scrolls_a_long_list() {
        let sections: Vec<_> = (0..41).map(|i| format!(r#"{{"name":"s{i}"}}"#)).collect();
        let mut h = start_with(
            "drag-long",
            &format!(r#"{{"workspaces":[{{"tabs":[{{}}]}}],"sections":[{}]}}"#, sections.join(",")),
        );
        let to = pos2(100.0, 695.0);
        h.drag("s0", to);
        for _ in 0..300 {
            h.frame(vec![]);
        }
        h.release(to);
        let names: Vec<_> = h.app.model.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!((names[0], names[40]), ("s1", "s0"), "the end of the list has space to drop on");
    }

    #[test]
    fn the_list_of_agents_includes_those_in_collapsed_sections() {
        let mut h = nested("collapse-agent", 0);
        h.run_claude();
        h.press(SHIFT_CMD, Key::R);
        h.enter("helper");
        let count = |h: &mut Harness| {
            h.frame(vec![]);
            h.texts.iter().filter(|(text, rect)| text == "helper" && rect.right() < 300.0).count()
        };
        assert_eq!(count(&mut h), 2, "below its tab and in the list");
        let outer = h.row("outer");
        h.click(outer);
        assert_eq!(count(&mut h), 1, "only in the list");
        h.press(CMD, Key::Num3);
        let agent = h.row("helper");
        h.click(agent);
        assert_eq!(h.app.model.active_term(), Some(1));
        h.click_close("outer");
        assert!(h.app.model.active_pane().unwrap().agent, "it still runs, and nothing asked first");
        assert_eq!(h.tree(), ["inner", " 1", "2", "3"]);
    }

    /// Starts with this content of `state.json`.
    fn start_with(test: &str, state: &str) -> Harness {
        let home = Home::new(test);
        let dir = Store::dir_in(&home.0);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), state).unwrap();
        Harness::start(home)
    }

    #[test]
    fn restores_a_state_without_sections() {
        let tabs = r#"{"name":"a","tabs":[{}]},{"name":"b","tabs":[{}]}"#;
        let h = start_with("no-sections", &format!(r#"{{"workspaces":[{tabs}],"active":1}}"#));
        assert_eq!((h.tree(), h.active()), (vec!["1".into(), "2".into()], (1, 0)));
        assert_eq!(h.app.error, None);
    }

    #[test]
    fn wrong_parents_lose_no_tabs() {
        let tab = |section: usize| format!(r#"{{"tabs":[{{}}],"section":{section}}}"#);
        let tabs = [0, 1, 2, 3, 99].map(tab).join(",");
        // `self` holds itself, `a` and `b` hold each other, and the parent of `lost` does not exist.
        let sections = r#"{"name":"self","parent":0},{"name":"a","parent":2},{"name":"b","parent":1},
            {"name":"lost","parent":99}"#;
        let state = format!(r#"{{"workspaces":[{tabs}],"sections":[{sections}],"active":1}}"#);
        let h = start_with("wrong-parents", &state);
        assert_eq!(h.tree(), ["self", " 1", "b", " a", "  2", " 3", "lost", " 4", "5"]);
        assert_eq!(h.app.model.active_term(), Some(2), "the order changed, but not the active tab");
        assert_eq!(h.app.error, None);
    }

    /// A program that does not exist, so that no shell can start.
    fn no_shell() -> Option<PathBuf> {
        Some("/nonexistent/shell".into())
    }

    #[test]
    fn the_last_pane_quits_despite_an_error() {
        for (test, fail) in [("quit-error", false), ("quit-shell-error", true)] {
            let mut h = Harness::new(test);
            h.poll();
            if fail {
                h.app.paths.shell = no_shell();
                h.press(CMD, Key::T);
                assert_eq!(h.ids(), [[1]]);
            } else {
                h.app.error = Some("Could not update".into());
            }
            assert!(h.app.error.is_some(), "{test}");
            h.press(CMD, Key::W);
            h.frame(vec![]);
            assert!(h.closing, "{test}: the window stays open");
            let Harness { app, home, .. } = h;
            drop(app);
            let mut store = Store::open(&Store::dir_in(&home.0)).unwrap().unwrap();
            assert_eq!(store.load().unwrap(), State::default(), "{test}: the closed tab comes back");
        }
    }

    #[test]
    fn keeps_the_state_if_no_shell_can_start() {
        let mut h = Harness::new("no-shell");
        h.rename("kept");
        h.poll();
        let file = Store::dir_in(&h.home.0).join("state.json");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("kept"));
        let Harness { app, home, .. } = h;
        drop(app);

        let ctx = egui::Context::default();
        let paths = Paths { home: Some(home.0.clone()), claude: None, shell: no_shell() };
        let app = App::start(&ctx, paths);
        let mut h = Harness {
            app,
            ctx,
            time: 0.0,
            texts: vec![],
            icons: vec![],
            cut_off: vec![],
            fills: vec![],
            hints: vec![],
            alerts: vec![],
            window: vec2(1100.0, 700.0),
            fullscreen: false,
            focused: false,
            copied: None,
            text_colors: vec![],
            closing: false,
            home,
        };
        h.poll();
        h.poll();
        assert!(h.app.model.tabs.is_empty() && !h.closing);
        let error = h.app.error.clone().unwrap();
        assert!(h.texts.iter().any(|(text, _)| *text == error), "{error} is not in {:?}", h.texts);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);

        h.click_text(&error);
        h.frame(vec![]);
        assert!(h.closing, "nothing is left to show");
        eframe::App::on_exit(&mut h.app);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    }

    #[test]
    fn a_font_error_stays_until_the_font_exists() {
        let mut h = Harness::new("font-error");
        h.home.configure("[font]\nfamily = \"No Such Font\"");
        h.poll();
        let error = Some(t!("error.font", family = "No Such Font"));
        assert_eq!(h.app.config.error, error);
        let pos = h.drag_font_size();
        h.release(pos);
        assert!(h.app.config.style.font.size > 13.0);
        assert_eq!(h.app.config.error, error, "changing the size does not fix the font");
        h.poll();
        assert_eq!(h.app.config.error, error);

        h.home.configure("[font]\nfamily = \"Menlo\"");
        h.poll();
        assert_eq!(h.app.config.error, None);
    }

    /// Mixes Latin and Japanese text, and has parts that go far up and down.
    const MIXED: &str = "Ågjy 日本語";

    impl Harness {
        fn set_font(&mut self, family: &str) {
            self.home.configure(&format!("[font]\nfamily = \"{family}\""));
            self.poll();
            self.frame(vec![]);
        }

        /// Sizes of this text wherever the last frame drew it, from top to bottom.
        fn text_sizes(&self, text: &str) -> Vec<egui::Vec2> {
            let mut rects: Vec<_> = self.texts.iter().filter(|(t, _)| t == text).map(|(_, rect)| *rect).collect();
            rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
            rects.iter().map(Rect::size).collect()
        }
    }

    #[test]
    fn all_of_the_main_window_uses_the_font_and_the_settings_do_not() {
        let mut h = Harness::new("font-parts");
        // The row of tabs shows with two tabs.
        h.press(CMD, Key::T);
        h.rename(MIXED);
        h.update_ready(Path::new("/nonexistent/cabostty.app"));
        h.app.error = Some("An error".into());
        h.press(CMD, Key::Comma);
        // The first frames only measure the window.
        (0..3).for_each(|_| h.frame(vec![]));
        let update = t!("update.ready", version = "9.9.9");
        // The name is in the title bar, the row of tabs and the sidebar.
        let main = [MIXED, t!("sidebar.sections"), &update, "An error"];
        let settings = [t!("settings.title"), t!("settings.appearance"), t!("settings.size"), t!("settings.reset")];
        let sizes = |h: &Harness, texts: &[&str]| texts.iter().map(|text| h.text_sizes(text)).collect::<Vec<_>>();
        let (main_menlo, settings_menlo) = (sizes(&h, &main), sizes(&h, &settings));
        assert_eq!(main_menlo.iter().map(Vec::len).collect::<Vec<_>>(), [3, 1, 1, 1], "{:?}", h.texts);
        assert!(settings_menlo.iter().all(|sizes| sizes.len() == 1), "{:?}", h.texts);

        // No other font is as narrow, so every text changes.
        h.set_font("Arial Narrow");
        assert_eq!(h.app.config.error, None);
        for ((text, menlo), now) in main.iter().zip(&main_menlo).zip(sizes(&h, &main)) {
            assert_eq!(now.len(), menlo.len(), "{text}");
            assert!(now.iter().zip(menlo).all(|(now, menlo)| now.x < menlo.x), "{text}: {now:?}, {menlo:?}");
        }
        assert_eq!(sizes(&h, &settings), settings_menlo);
        assert!(!h.cut_off.iter().any(|text| main.contains(&text.as_str())), "{:?}", h.cut_off);

        h.set_font("No Such Font");
        assert!(h.app.config.error.is_some());
        // The error about the font moves things, but changes no size.
        assert_eq!((sizes(&h, &main), sizes(&h, &settings)), (main_menlo, settings_menlo));
    }

    #[test]
    fn the_heading_and_the_buttons_of_the_sidebar_do_not_overlap() {
        let mut h = Harness::new("heading");
        let heading = t!("sidebar.sections");
        for family in ["Menlo", "Courier New", "Monaco", "Andale Mono", "PT Mono", "Arial Narrow"] {
            for (width, beside) in [(100.0, false), (220.0, true)] {
                h.home.configure(&format!("[font]\nfamily = \"{family}\"\n[layout]\nsidebar_width = {width}"));
                h.poll();
                (0..2).for_each(|_| h.frame(vec![]));
                assert_eq!(h.app.config.error, None);
                let text = h.texts.iter().find(|(text, _)| text == heading).unwrap().1;
                let row = Rect::from_min_max(pos2(0.0, 28.0), pos2(width, 60.0));
                let buttons = [Icon::FolderPlus, Icon::FolderOpen, Icon::Plus].map(|icon| {
                    let center = h.top_button(icon);
                    h.frame(vec![Event::PointerMoved(center)]);
                    let button = h.fills.iter().find(|r| r.contains(center) && r.height() == 20.0);
                    *button.unwrap_or_else(|| panic!("{family} {width} {icon:?}: {:?}", h.fills))
                });
                assert!(buttons.iter().all(|b| b.width() >= 24.0 && row.contains_rect(*b)), "{width}: {buttons:?}");
                assert!(buttons.windows(2).all(|b| b[0].right() < b[1].left()), "{width}: {buttons:?}");
                assert!(row.x_range().contains(text.left()) && row.x_range().contains(text.right()));
                assert!(!buttons.iter().any(|b| b.intersects(text)), "{family} {width}: {text:?}, {buttons:?}");
                assert_eq!(buttons.iter().all(|b| b.y_range().contains(text.center().y)), beside, "{family} {width}");
            }
        }
    }

    #[test]
    fn zooming_changes_only_the_terminal() {
        let mut h = Harness::new("font-zoom");
        h.press(CMD, Key::T);
        h.rename(MIXED);
        let id = h.app.model.active_term().unwrap();
        h.frame(vec![]);
        let (sizes, cell) = (h.text_sizes(MIXED), h.size(id));
        assert_eq!(sizes.len(), 3);
        for (key, larger) in [(Key::Plus, true), (Key::Minus, false)] {
            (0..6).for_each(|_| h.press(CMD, key));
            h.frame(vec![]);
            if larger {
                assert!(h.size(id).cell_h > cell.cell_h);
            }
            assert_eq!(h.text_sizes(MIXED), sizes);
        }
    }

    #[test]
    fn icons_do_not_overlap_in_a_narrow_sidebar() {
        let mut h = Harness::new("icons-narrow");
        h.new_section();
        h.enter("a");
        h.click_section_button("a", 2);
        h.enter("b");
        h.click_section_button("b", 2);
        h.enter("c");
        for width in [100.0, 110.0, 130.0, 220.0] {
            h.home.configure(&format!("[layout]\nsidebar_width = {width}"));
            h.poll();
            for name in ["a", "b", "c"] {
                let row = h.row(name);
                h.frame(vec![Event::PointerMoved(row)]);
                let on_row: Vec<_> = h.icons.iter().filter(|(_, rect)| rect.y_range().contains(row.y)).collect();
                // The buttons always show, and the triangle and the folder if there is room.
                assert!(on_row.len() >= 3 && (width < 200.0 || on_row.len() == 5), "{name} at {width}: {on_row:?}");
                for (i, (_, a)) in on_row.iter().enumerate() {
                    assert!(!on_row[..i].iter().any(|(_, b)| a.intersects(*b)), "{name} at {width}: {on_row:?}");
                }
            }
        }
    }

    #[test]
    fn icons_do_not_depend_on_the_font_or_the_zoom() {
        let mut h = with_bar("icons", 2);
        h.press(CMD, Key::D);
        let row = h.row("work");
        h.frame(vec![Event::PointerMoved(row)]);
        // In the order they are drawn.
        let icons = |h: &Harness| h.icons.iter().map(|(icon, rect)| (icon.clone(), rect.size())).collect::<Vec<_>>();
        let before = icons(&h);
        for icon in [Icon::FolderPlus, Icon::FolderOpen, Icon::Plus, Icon::Folder, Icon::ChevronDown, Icon::Prompt] {
            assert!(!h.find_icons(icon).is_empty(), "{icon:?} in {before:?}");
        }
        (0..6).for_each(|_| h.press(CMD, Key::Plus));
        h.frame(vec![Event::PointerMoved(row)]);
        assert_eq!(icons(&h), before);
        for family in ["Courier New", "Arial Narrow"] {
            h.set_font(family);
            let row = h.row("work");
            h.frame(vec![Event::PointerMoved(row)]);
            assert_eq!(icons(&h), before, "{family}");
        }
    }

    #[test]
    fn names_fit_their_rows_in_any_font() {
        const PANE: &str = "Ågjy ペイン";
        let mut h = Harness::with_panes("font-rows");
        h.rename(MIXED);
        let pane = h.app.model.active_term().unwrap();
        h.set_title(pane, PANE);
        for family in ["Menlo", "Courier New", "Monaco", "Andale Mono", "PT Mono", "Arial Narrow"] {
            h.set_font(family);
            assert_eq!(h.app.config.error, None);
            for c in MIXED.chars().chain("…".chars()).filter(|c| *c != ' ') {
                let known = h.ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::monospace(13.0), c));
                assert!(known, "{c} in {family}");
            }
            for name in [MIXED, PANE] {
                let row = h.row(name);
                h.frame(vec![Event::PointerMoved(row)]);
                // The row lights up, and is the smallest rectangle there.
                let fills = h.fills.iter().filter(|fill| fill.contains(row));
                let fill = *fills.min_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
                let text = h.texts.iter().find(|(text, rect)| text == name && rect.center() == row).unwrap().1;
                assert!(fill.contains_rect(text), "{name} in {family}: {fill:?} {text:?}");
                assert!((fill.center().y - text.center().y).abs() < 2.5, "{name} in {family}: {fill:?} {text:?}");
            }
            assert_eq!(h.cut_off, Vec::<String>::new(), "{family}");

            h.press(CMD, Key::R);
            h.frame(vec![]);
            h.frame(vec![]);
            assert!(h.app.rename.is_some() && h.text_sizes(MIXED).len() == 2, "{family}: {:?}", h.texts);
            assert_eq!(h.cut_off, Vec::<String>::new(), "{family}");
            h.press(Modifiers::NONE, Key::Escape);
            h.frame(vec![]);
        }
    }

    #[test]
    fn applies_the_configuration_unless_it_has_a_mistake() {
        let mut h = Harness::new("config");
        let normal = h.size(1);
        h.home.configure("[font]\nsize = 20\n[colors]\naccent = \"#112233\"");
        h.poll();
        let style = h.app.config.style.clone();
        assert_eq!((style.font.size, style.colors.accent), (20.0, style::rgb(0x112233)));
        h.frame(vec![]);
        assert!(h.size(1).cell_h > normal.cell_h, "the terminal uses the new size");
        assert_eq!((h.app.config.valid, &h.app.config.error), (true, &None));

        for mistake in ["[font]\nsize = 0", "[font]\nsiez = 10", "[font"] {
            h.home.configure(mistake);
            h.poll();
            assert_eq!(h.app.config.style, style, "{mistake}");
            assert!(!h.app.config.valid && h.app.config.error.is_some(), "{mistake}");
        }

        h.home.configure("[font]\nsize = 10");
        h.poll();
        assert_eq!(h.app.config.style.font.size, 10.0);
        assert_eq!((h.app.config.valid, &h.app.config.error), (true, &None));
    }

    impl Harness {
        fn config_file(&self) -> String {
            std::fs::read_to_string(self.home.0.join(".config/cabostty/config.toml")).unwrap()
        }

        /// Opens the settings and drags the font size to a larger one, without releasing the button.
        /// Without a real window, egui draws the settings inside the main one.
        fn drag_font_size(&mut self) -> Pos2 {
            self.press(CMD, Key::Comma);
            // The first frames only measure the window.
            (0..3).for_each(|_| self.frame(vec![]));
            let label = self.texts.iter().find(|(text, _)| text == t!("settings.size")).unwrap().1;
            let value =
                self.texts.iter().find(|(_, r)| r.left() > label.right() && r.y_range().contains(label.center().y));
            let mut pos = value.unwrap().1.center();
            self.frame(vec![Event::PointerMoved(pos)]);
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.frame(vec![Event::PointerButton { pos, button, pressed: true, modifiers }]);
            for _ in 0..5 {
                pos.x += 10.0;
                self.frame(vec![Event::PointerMoved(pos)]);
            }
            pos
        }

        fn release(&mut self, pos: Pos2) {
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.frame(vec![Event::PointerButton { pos, button, pressed: false, modifiers }]);
        }
    }

    #[test]
    fn settings_apply_at_once_and_are_saved_on_release() {
        let mut h = Harness::new("settings-save");
        let (normal, file) = (h.size(1), h.config_file());
        let pos = h.drag_font_size();
        let size = h.app.config.style.font.size;
        assert!(size > 13.0, "{size}");
        assert!(h.size(1).cell_h > normal.cell_h, "the terminal uses the new size");
        h.poll();
        assert_eq!(h.app.config.style.font.size, size, "reading the file must not undo the change");
        assert_eq!(h.config_file(), file, "not saved during the drag");

        h.release(pos);
        let saved = h.config_file();
        assert_eq!(style::parse(&saved).unwrap(), h.app.config.style);
        assert_ne!(saved, file);

        // Later changes to the file win, so it is not saved again.
        h.home.configure("[font]\nsize = 10");
        let file = h.config_file();
        h.poll();
        h.frame(vec![]);
        assert_eq!((h.app.config.style.font.size, h.config_file()), (10.0, file));
        assert_eq!(h.app.error, None);
    }

    #[test]
    fn unsaved_settings_are_saved_on_exit() {
        let mut h = Harness::new("settings-exit");
        h.drag_font_size();
        let style = h.app.config.style.clone();
        assert_ne!(style::parse(&h.config_file()).unwrap(), style);
        let h = h.restart();
        assert_eq!(h.app.config.style, style);
    }

    #[test]
    fn settings_cannot_change_a_file_with_a_mistake() {
        let mut h = Harness::new("settings-mistake");
        h.home.configure("[font]\nsize = 0");
        h.poll();
        let (style, file) = (h.app.config.style.clone(), h.config_file());
        let pos = h.drag_font_size();
        h.release(pos);
        assert_eq!((&h.app.config.style, h.config_file()), (&style, file));
    }

    impl Harness {
        /// Makes an update of `app` ready to install.
        fn update_ready(&mut self, app: &Path) {
            let (updater, events, _) = Updater::fake();
            self.app.updates = Updates::new(Some(updater));
            events.send(update::Event::Ready(Update::fake("9.9.9", app))).unwrap();
            self.frame(vec![]);
        }

        fn click_text(&mut self, text: &str) {
            let found = self.texts.iter().find(|(t, _)| t == text);
            let pos = found.unwrap_or_else(|| panic!("{text} is not in {:?}", self.texts)).1.center();
            self.click(pos);
        }
    }

    #[test]
    fn updating_quits_at_the_first_click_without_an_agent() {
        let mut h = Harness::new("update");
        h.update_ready(Path::new("/nonexistent/cabostty.app"));
        assert!(!h.closing);
        h.click_text(&t!("update.ready", version = "9.9.9"));
        assert!(h.closing);
    }

    #[test]
    fn updating_takes_two_clicks_while_an_agent_runs() {
        let mut h = Harness::new("update-agent");
        h.run_claude();
        h.update_ready(Path::new("/nonexistent/cabostty.app"));
        h.click_text(&t!("update.ready", version = "9.9.9"));
        assert!(!h.closing, "the first click only asks");
        h.frame(vec![]);
        h.click_text(t!("update.confirm"));
        assert!(h.closing);
    }

    #[test]
    fn shows_an_error_of_the_updater() {
        let mut h = Harness::new("update-error");
        let (updater, events, _) = Updater::fake();
        h.app.updates = Updates::new(Some(updater));
        events.send(update::Event::DownloadFailed("disk full".into())).unwrap();
        h.frame(vec![]);
        assert_eq!(h.app.error, Some(t!("error.update", error = "disk full")));
    }

    #[test]
    fn saves_the_state_before_installing_an_update() {
        let mut h = Harness::new("update-exit");
        // Let the update replace the directory of the state. A state saved after that would be in the new one.
        let dir = Store::dir_in(&h.home.0);
        let staged = dir.with_file_name(".cabostty-update").join("cabostty.app");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("new"), "").unwrap();
        h.update_ready(&dir);
        h.rename("changed");
        eframe::App::on_exit(&mut h.app);
        assert!(dir.join("new").exists(), "the update is installed");
        assert!(!dir.join("state.json").exists(), "the state was saved after the update was installed");
        // Saving again writes nothing, so the change was saved on exit.
        h.app.save();
        assert!(!dir.join("state.json").exists(), "the state was not saved");
    }

    impl Harness {
        /// Where the row of tabs is, if it shows.
        fn bar(&self) -> Rect {
            let top = if self.fullscreen { 0.0 } else { 28.0 };
            Rect::from_min_max(pos2(self.sidebar_right() + 8.0, top), pos2(self.window.x, top + 28.0))
        }

        /// The names in the row of tabs, from left to right. Empty while it is hidden.
        fn bar_names(&mut self) -> Vec<String> {
            self.frame(vec![]);
            let bar = self.bar();
            // The highlight of the active tab always shows. Without the row, the terminal is there.
            if !self.fills.iter().any(|r| bar.contains(r.center()) && r.height() == 22.0) {
                return vec![];
            }
            let mut names: Vec<_> = self.texts.iter().filter(|(_, rect)| bar.contains(rect.left_center())).collect();
            names.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            names.into_iter().map(|(name, _)| name.clone()).collect()
        }

        /// Position of a name in the row of tabs.
        fn bar_tab(&mut self, label: &str) -> Pos2 {
            self.frame(vec![]);
            let bar = self.bar();
            let name = self.texts.iter().find(|(text, rect)| text == label && bar.contains(rect.left_center()));
            name.unwrap_or_else(|| panic!("{label} is not in {:?}", self.texts)).1.left_center() + vec2(2.0, 0.0)
        }

        /// The highlight of the active tab in the row, while the pointer is elsewhere.
        fn bar_active(&mut self) -> Rect {
            self.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
            let bar = self.bar();
            let marks: Vec<_> = self
                .fills
                .iter()
                .filter(|r| bar.contains(r.center()) && r.height() == 22.0 && r.width() > 50.0)
                .collect();
            assert_eq!(marks.len(), 1, "{marks:?}");
            *marks[0]
        }

        /// The × of a tab in the row, with the pointer on it.
        fn bar_close(&mut self, label: &str) -> Pos2 {
            let tab = self.bar_tab(label);
            self.frame(vec![Event::PointerMoved(tab)]);
            let bar = self.bar();
            let crosses = self.find_icons(Icon::Close).into_iter().filter(|c| bar.contains(*c) && c.x > tab.x);
            let cross = crosses.min_by(|a, b| a.x.total_cmp(&b.x)).expect("a × shows");
            self.frame(vec![Event::PointerMoved(cross)]);
            cross
        }

        /// The `+`, which is right of the tabs. `tabs` is how many show in full width.
        fn bar_plus(&self, tabs: usize) -> Pos2 {
            self.bar().left_top() + vec2(4.0 + 180.0 * tabs as f32 + 13.0, 14.0)
        }

        fn label(&self) -> &str {
            self.app.model.tabs[self.app.model.active].label()
        }

        /// Runs a command, to see that the active terminal gets the keyboard input. The last frame shows its output.
        fn check_input(&mut self) {
            self.wait_for_shell();
            self.enter("echo typed-$((40+2))");
            self.wait("the terminal gets input", |app| screen(app).contains("typed-42"));
            // The output can arrive after the frame that `wait` drew.
            self.frame(vec![]);
        }
    }

    /// The tabs `a`, `b` and `c` in the section `work`, which also holds `sub` with `d` and `e`. `f` is outside.
    fn with_bar(test: &str, active: usize) -> Harness {
        let tab = |name: &str, section: &str| format!(r#"{{"name":"{name}","tabs":[{{}}]{section}}}"#);
        let (sub, work) = (r#","section":1"#, r#","section":0"#);
        let tabs = [tab("d", sub), tab("e", sub), tab("a", work), tab("b", work), tab("c", work), tab("f", "")];
        let sections = r#"{"name":"work","parent":null},{"name":"sub","parent":0}"#;
        let tabs = tabs.join(",");
        start_with(test, &format!(r#"{{"workspaces":[{tabs}],"sections":[{sections}],"active":{active}}}"#))
    }

    #[test]
    fn the_tab_bar_shows_the_section_of_the_active_tab() {
        let mut h = with_bar("bar-section", 2);
        assert_eq!(h.bar_names(), ["a", "b", "c"]);
        let first = h.bar_active();
        h.press(CMD, Key::Num4);
        assert_eq!(h.bar_names(), ["a", "b", "c"]);
        assert!(h.bar_active().left() >= first.right(), "the highlight moves to b");
        h.press(CMD, Key::Num1);
        assert_eq!(h.bar_names(), ["d", "e"]);
        h.press(CMD, Key::Num6);
        assert_eq!(h.bar_names(), [""; 0], "f is alone");

        // Hidden in the sidebar, but not here.
        h.press(CMD, Key::Num5);
        h.app.model.toggle_section(1);
        assert_eq!(h.bar_names(), ["a", "b", "c"]);
        h.app.model.toggle_section(1);

        let id = |h: &Harness, name: &str| h.app.model.tabs.iter().find(|t| t.label() == name).unwrap().id;
        let (a, c, f) = (id(&h, "a"), id(&h, "c"), id(&h, "f"));
        h.app.model.move_tab(c, Some(1), Some(a));
        assert_eq!(h.bar_names(), ["c", "a", "b"]);
        assert_eq!(h.bar_active(), first, "c is still active");
        h.app.model.move_tab(f, Some(1), None);
        assert_eq!(h.bar_names(), ["c", "a", "b", "f"]);
        h.rename("new name");
        assert_eq!(h.bar_names(), ["new name", "a", "b", "f"]);
        h.app.model.move_tab(c, None, None);
        assert_eq!(h.bar_names(), [""; 0], "it follows the active tab to another section");
    }

    #[test]
    fn a_click_in_the_tab_bar_selects_the_tab() {
        let mut h = with_bar("bar-select", 2);
        let old = h.size(4);
        h.press(CMD, Key::Plus);
        let tab = h.bar_tab("b");
        h.click(tab);
        assert_eq!(h.label(), "b");
        assert_ne!(h.size(4), old, "the pane was not drawn in the frame of the click");
        h.check_input();
    }

    #[test]
    fn the_plus_in_the_tab_bar_is_like_the_shortcut() {
        let run = |test: &str, open: fn(&mut Harness)| {
            let mut h = with_bar(test, 3);
            h.wait_for_shell();
            h.enter("cd /usr/share");
            let dir = Some(PathBuf::from("/usr/share"));
            h.wait("the directory changed", |app| app.active_cwd() == dir);
            open(&mut h);
            assert_eq!(h.app.model.active_pane().unwrap().cwd, Some(h.home.first_dir()));
            let result = (h.tree(), h.active());
            h.check_input();
            result
        };
        let click = run("bar-plus", |h| {
            let plus = h.bar_plus(3);
            h.click(plus);
        });
        assert_eq!(click, run("bar-plus-key", |h| h.press(CMD, Key::T)));
        assert_eq!(click.0, ["work", " sub", "  1", "  2", " 3", " 4", " 5", " 7", "6"]);
        assert_eq!(click.1, (5, 0));
    }

    #[test]
    fn closing_in_the_tab_bar_asks_while_an_agent_runs() {
        let mut h = with_bar("bar-agent", 2);
        h.run_claude();
        let count = h.app.model.tabs.len();
        let close = h.bar_close("a");
        h.click(close);
        h.frame(vec![]);
        assert_eq!(h.app.model.tabs.len(), count, "the first click only asks");
        assert_eq!(h.app.close_armed(), Some(Target::Tab(h.app.model.tabs[2].id)));
        let notice = h.texts.iter().find(|(text, _)| text == t!("notice.close_tab")).expect("the notice shows").1;
        assert!(notice.top() >= h.bar().bottom(), "the notice is below the row");
        assert_eq!(h.bar_close("a"), close, "the tabs stay where they are");
        h.click(close);
        assert_eq!(h.bar_names(), ["b", "c"]);
        assert_eq!(h.label(), "b");
    }

    #[test]
    fn a_double_click_in_the_tab_bar_closes_only_one_tab() {
        let mut h = with_bar("bar-double", 2);
        let close = h.bar_close("a");
        h.click(close);
        // b moves under the pointer.
        h.frame(vec![]);
        h.click_again(close);
        h.click_again(close);
        assert_eq!(h.bar_names(), ["b", "c"]);
        // Later, a click is a new one.
        h.click(close);
        assert_eq!(h.bar_names(), [""; 0]);
        assert_eq!(h.label(), "c");
    }

    #[test]
    fn a_double_click_on_the_plus_closes_nothing() {
        let mut h = with_bar("bar-double-plus", 2);
        // At the right end of three tabs in full width, and with less and more room than that.
        let fits = h.bar().left() + 8.0 + 3.0 * 180.0 + 26.0;
        let mut hit = false;
        for room in [-60.0, 0.0, 26.0, 60.0] {
            h.window.x = fits + room;
            h.frame(vec![]);
            let plus = pos2(h.bar_plus(3).x + f32::min(room, 0.0), h.bar().center().y);
            h.click(plus);
            h.frame(vec![]);
            let opened = h.app.model.active_term().unwrap();
            assert!(opened > 6, "at {room}");
            hit |= h.find_icons(Icon::Close).iter().any(|cross| cross.distance(plus) < 8.0);
            h.click_again(plus);
            assert!(h.app.sessions.contains_key(&opened), "at {room}");
            for id in h.ids().concat().into_iter().filter(|&id| id > 6) {
                h.app.close(id);
            }
            h.app.model.focus(3);
        }
        assert!(hit, "the × of the new tab was never where the + had been");
    }

    #[test]
    fn a_click_in_the_tab_bar_ends_a_rename() {
        let mut h = with_bar("bar-rename", 2);
        h.press(CMD, Key::R);
        h.frame(vec![Event::Text("a much longer name".into())]);
        let tab = h.bar_tab("b");
        h.click(tab);
        h.frame(vec![]);
        assert!(h.app.rename.is_none());
        assert_eq!(h.bar_names(), ["a much longer name", "b", "c"]);
        assert_eq!(h.label(), "b");
        h.check_input();

        // Closing the tab that is being renamed.
        h.press(CMD, Key::R);
        h.frame(vec![Event::Text("x".into())]);
        let close = h.bar_close("b");
        h.click(close);
        h.frame(vec![]);
        assert!(h.app.rename.is_none());
        assert_eq!(h.bar_names(), ["a much longer name", "c"]);
        h.check_input();
    }

    #[test]
    fn the_terminal_makes_room_for_the_tab_bar() {
        for fullscreen in [false, true] {
            let mut h = Harness::new(if fullscreen { "bar-room-full" } else { "bar-room" });
            h.fullscreen = fullscreen;
            h.frame(vec![]);
            let full = h.size(1);
            assert_eq!(h.bar_names(), [""; 0], "one tab needs no row");
            h.press(CMD, Key::T);
            h.rename("second");
            assert_eq!(h.bar_names().len(), 2);
            assert!(h.size(2).rows < full.rows && h.size(2).cols == full.cols);
            let first = h.bar_names()[0].clone();
            let tab = h.bar_tab(&first);
            h.click(tab);
            assert_eq!(h.active(), (0, 0));
            assert_eq!(h.size(1), h.size(2));
            h.check_input();
            let bottom = h.bar().bottom();
            let typed = h.texts.iter().filter(|(text, _)| text.contains("typed"));
            let tops: Vec<_> = typed.map(|(_, rect)| rect.top()).collect();
            assert!(!tops.is_empty() && tops.iter().all(|&top| top >= bottom), "{tops:?}");

            h.app.error = Some("broken".into());
            h.frame(vec![]);
            let error = h.texts.iter().find(|(text, _)| text == "broken").unwrap().1;
            assert!(error.top() >= bottom, "the error is below the row");
            h.app.error = None;

            let close = h.bar_close("second");
            h.click(close);
            assert_eq!(h.ids(), [[1]]);
            assert_eq!(h.bar_names(), [""; 0]);
            assert_eq!(h.size(1), full, "the terminal uses the space again");
        }
    }

    #[test]
    fn many_tabs_scroll_to_the_active_one() {
        let long = "a very long name that does not fit ".repeat(5);
        let tabs: Vec<_> = (0..30).map(|i| format!(r#"{{"name":"{i} {long}","tabs":[{{}}]}}"#)).collect();
        let mut h = start_with("bar-many", &format!(r#"{{"workspaces":[{}],"active":20}}"#, tabs.join(",")));
        let check = |h: &mut Harness, what: &str| {
            let (active, bar) = (h.bar_active(), h.bar());
            assert!(active.width() > 80.0, "{what}: {active:?}");
            // The + is right of the tabs.
            let tabs = bar.with_max_x(bar.right() - 26.0).expand(1.0);
            assert!(tabs.contains_rect(active), "{what}: {active:?} is not in {tabs:?}");
            let label = h.label().to_owned();
            let name = h.texts.iter().find(|(text, rect)| *text == label && bar.contains(rect.left_center()));
            let name = name.unwrap_or_else(|| panic!("{what}: no name")).1;
            assert!(active.contains_rect(name), "{what}: {name:?} is not in {active:?}");
        };
        check(&mut h, "at the start");
        for key in [Key::OpenBracket, Key::CloseBracket] {
            for _ in 0..30 {
                h.press(SHIFT_CMD, key);
                let what = format!("tab {}", h.app.model.active);
                check(&mut h, &what);
            }
        }
        for width in [1600.0, 700.0, 400.0] {
            h.window.x = width;
            check(&mut h, &format!("width {width}"));
        }
        h.window.x = 1100.0;
        let (active, last) = (h.app.model.tabs[h.app.model.active].id, h.app.model.tabs[29].id);
        h.app.model.move_tab(active, None, Some(last));
        check(&mut h, "moved");
        h.press(CMD, Key::T);
        h.frame(vec![]);
        h.rename("new");
        check(&mut h, "opened");

        // The user can scroll away from it, also with a wheel that only goes up and down.
        let pos = h.bar().center();
        h.frame(vec![Event::PointerMoved(pos)]);
        let (unit, delta) = (egui::MouseWheelUnit::Point, vec2(0.0, 5000.0));
        let (phase, source) = (egui::TouchPhase::Move, egui::MouseWheelSource::Unknown);
        h.frame(vec![Event::MouseWheel { unit, delta, phase, source, modifiers: Modifiers::NONE }]);
        for _ in 0..60 {
            h.frame(vec![]);
        }
        let names = h.bar_names();
        assert!(names[0].starts_with("0 ") && !names.contains(&"new".to_owned()), "{names:?}");

        // The full name shows in a tooltip, and a click still selects.
        h.frame(vec![Event::PointerMoved(pos2(800.0, 400.0))]);
        let tab = h.bar_tab(&names[1]);
        h.time += 1.0;
        h.frame(vec![Event::PointerMoved(tab)]);
        h.time += 1.0;
        (0..3).for_each(|_| h.frame(vec![]));
        let bottom = h.bar().bottom();
        let tooltips = h.texts.iter().filter(|(t, r)| *t == names[1] && r.top() > tab.y && r.left() > 230.0);
        assert!(tooltips.count() == 1, "{bottom}: {:?}", h.texts);
        h.click(tab);
        assert_eq!(h.label(), names[1]);
        check(&mut h, "clicked");
    }

    #[test]
    fn the_tab_bar_marks_an_agent_that_needs_an_answer() {
        let mut h = with_bar("bar-alert", 3);
        h.run_claude();
        let alerts = |h: &mut Harness| {
            h.frame(vec![]);
            let bar = h.bar();
            h.alerts.iter().copied().filter(|&dot| bar.contains(dot)).collect::<Vec<_>>()
        };
        h.set_own_status("busy");
        assert_eq!(alerts(&mut h), []);
        h.set_own_status("waiting");
        // Also in a tab that is not active.
        h.press(CMD, Key::Num3);
        let dots = alerts(&mut h);
        let (b, c) = (h.bar_tab("b"), h.bar_tab("c"));
        assert!(dots.len() == 1 && dots[0].x < b.x && b.x - dots[0].x < 20.0 && b.x < c.x, "{dots:?} {b:?}");
        h.press(CMD, Key::Num4);
        h.set_own_status("idle");
        assert_eq!(alerts(&mut h), []);
    }
    pub(super) fn release(modifiers: Modifiers, key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }
    }

    impl Harness {
        /// Creates directories in the home.
        fn make_dirs<const N: usize>(&self, names: [&str; N]) -> [PathBuf; N] {
            names.map(|name| {
                let dir = self.home.0.join(name);
                std::fs::create_dir_all(&dir).unwrap();
                dir
            })
        }

        /// The dialog gives this answer from now on. Returns the number of times it was opened.
        fn answer_dialog(&mut self, answer: Option<&Path>) -> std::rc::Rc<std::cell::Cell<usize>> {
            let (opened, answer) = (std::rc::Rc::<std::cell::Cell<usize>>::default(), answer.map(PathBuf::from));
            let count = opened.clone();
            self.app.directory_dialog = Box::new(move |_| {
                count.set(count.get() + 1);
                answer.clone()
            });
            opened
        }

        /// Presses a key and releases it. `press` and `enter` leave it down, and then egui takes the next press
        /// as holding it.
        fn tap(&mut self, modifiers: Modifiers, key: Key) {
            self.frame(vec![release(modifiers, key), key_event(modifiers, key)]);
            self.frame(vec![release(modifiers, key)]);
        }

        /// Starts with these directories in the list, the first one at the top, and opens the menu.
        fn open_menu(&mut self, dirs: &[PathBuf]) {
            self.app.model.recent_dirs = dirs.to_vec();
            self.tap(CMD, Key::O);
            assert!(self.app.directory_menu.is_some());
        }

        fn open_directory_button(&self) -> Pos2 {
            self.find_icons(Icon::FolderOpen)[0]
        }

        /// Middle of this text in the menu, which is drawn last.
        fn in_menu(&self, text: &str) -> Pos2 {
            let found = self.texts.iter().rfind(|(t, _)| t == text);
            found.unwrap_or_else(|| panic!("{text} is not in {:?}", self.texts)).1.center()
        }

        /// Directory of the active pane when it was opened.
        fn active_dir(&self) -> &Path {
            self.app.model.active_pane().unwrap().cwd.as_deref().unwrap()
        }

        /// What is typed reaches the active terminal again.
        fn check_focus(&mut self) {
            self.frame(vec![]);
            self.frame(vec![]);
            assert!(self.ctx.memory(|m| m.focused()).is_some());
            self.check_input();
        }
    }

    #[test]
    fn chosen_directories_are_remembered() {
        let mut h = Harness::new("recent");
        let dirs = h.make_dirs(["a", "b", "c", "d", "e", "f"]);
        // Without a list, both open the dialog directly.
        let opened = h.answer_dialog(None);
        h.tap(CMD, Key::O);
        let button = h.open_directory_button();
        h.click(button);
        assert_eq!((opened.get(), h.ids().len(), h.app.model.recent_dirs.len()), (2, 1, 0), "canceled");
        assert!(h.app.directory_menu.is_none());

        h.answer_dialog(Some(&dirs[0]));
        h.tap(CMD, Key::O);
        assert_eq!((h.ids().len(), h.active_dir()), (2, &*dirs[0]));
        for dir in &dirs[1..] {
            let opened = h.answer_dialog(Some(dir));
            // The second ⌘O opens the dialog.
            h.tap(CMD, Key::O);
            assert_eq!(opened.get(), 0);
            h.tap(CMD, Key::O);
            assert_eq!((opened.get(), h.active_dir()), (1, &**dir));
            assert!(h.app.directory_menu.is_none());
        }
        let newest = |order: [usize; 5]| order.map(|i| dirs[i].clone());
        assert_eq!(h.app.model.recent_dirs, newest([5, 4, 3, 2, 1]));
        h.answer_dialog(Some(&dirs[3]));
        h.tap(CMD, Key::O);
        h.tap(CMD, Key::O);
        assert_eq!(h.app.model.recent_dirs, newest([3, 5, 4, 2, 1]), "chosen again in the dialog");
        h.answer_dialog(None);
        h.tap(CMD, Key::O);
        h.tap(CMD, Key::O);
        assert_eq!(h.app.model.recent_dirs, newest([3, 5, 4, 2, 1]), "canceled");

        let mut h = h.restart();
        assert_eq!(h.app.model.recent_dirs, newest([3, 5, 4, 2, 1]));
        let tabs = h.ids().len();
        h.tap(CMD, Key::O);
        for text in ["d", "~/d", "~/b"] {
            h.in_menu(text);
        }
        h.tap(Modifiers::NONE, Key::ArrowDown);
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!((h.ids().len(), h.active_dir()), (tabs + 1, &*dirs[5]));
        assert_eq!(h.app.model.recent_dirs, newest([5, 3, 4, 2, 1]), "chosen again in the menu");
    }

    #[test]
    fn the_menu_opens_tabs_where_the_dialog_does() {
        let mut h = Harness::new("recent-section");
        let dirs = h.make_dirs(["a", "b"]);
        h.new_section();
        h.escape();
        let section = h.app.model.sections[0].id;
        let tab = h.app.model.tabs[0].id;
        h.app.model.move_tab(tab, Some(section), None);
        h.open_menu(&dirs);
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!((h.app.model.active_section(), h.active_dir()), (Some(section), &*dirs[0]));

        let button = h.open_directory_button();
        h.click(button);
        let entry = h.in_menu("b");
        h.click(entry);
        assert_eq!((h.app.model.active_section(), h.active_dir()), (None, &*dirs[1]));

        // Also through the dialog.
        h.app.model.focus(1);
        let chosen = h.make_dirs(["c", "d"]);
        h.answer_dialog(Some(&chosen[0]));
        h.click(button);
        let entry = h.in_menu(t!("directories.another"));
        h.click(entry);
        assert_eq!((h.app.model.active_section(), h.active_dir()), (None, &*chosen[0]));
        h.app.model.focus(1);
        h.answer_dialog(Some(&chosen[1]));
        h.tap(CMD, Key::O);
        h.tap(CMD, Key::O);
        assert_eq!((h.app.model.active_section(), h.active_dir()), (Some(section), &*chosen[1]));
    }

    #[test]
    fn keys_go_only_to_the_menu() {
        let mut h = Harness::new("recent-keys");
        let dirs = h.make_dirs(["a", "b"]);
        h.wait_for_shell();
        h.press(CMD, Key::D);
        h.wait_for_shell();
        // Shows what is typed, also control characters.
        h.enter("stty -echoctl; echo sta''rted; cat -v");
        h.wait("cat runs", |app| screen(app).contains("started"));
        let before = screen(&h.app);
        let layout = (h.ids(), h.active());

        // What is pressed with ⌘O in one frame does not reach the terminal either.
        h.app.model.recent_dirs = dirs.to_vec();
        h.frame(vec![key_event(CMD, Key::O), key_event(CMD, Key::W), Event::Text("x".into())]);
        h.frame(vec![release(CMD, Key::O)]);
        let check_shortcuts = |h: &mut Harness| {
            for (modifiers, key) in [
                (CMD, Key::T),
                (CMD, Key::D),
                (CMD, Key::W),
                (CMD, Key::R),
                (CMD, Key::OpenBracket),
                (CMD, Key::Plus),
                (CMD, Key::Comma),
                (Modifiers::NONE, Key::Tab),
                (Modifiers::NONE, Key::ArrowLeft),
                (Modifiers::NONE, Key::A),
            ] {
                h.tap(modifiers, key);
            }
            let ime = egui::ImeEvent::Commit("い".into());
            h.frame(vec![Event::Text("y".into()), Event::Paste("z".into()), Event::Copy, Event::Ime(ime)]);
            assert!(h.app.directory_menu.is_some() && h.app.rename.is_none() && h.app.config.settings.is_none());
            assert_eq!((h.ids(), h.active(), h.app.font_size()), (layout.0.clone(), layout.1, 13.0));
        };
        check_shortcuts(&mut h);
        h.frame(vec![key_event(Modifiers::NONE, Key::Escape), Event::Text("v".into())]);
        assert!(h.app.directory_menu.is_none());

        // The Enter that chooses opens only the tab.
        h.open_menu(&dirs);
        let enter = [release(Modifiers::NONE, Key::Enter), key_event(Modifiers::NONE, Key::Enter)];
        h.frame(enter.into_iter().chain([Event::Text("w".into())]).collect());
        assert_eq!(h.ids().len(), 2);
        h.app.model.focus(layout.0[0][1]);
        h.frame(vec![]);
        h.frame(vec![Event::Text("end".into()), key_event(Modifiers::NONE, Key::Enter)]);
        h.wait("the input arrives", |app| screen(app).matches("end").count() == 2);
        let typed = screen(&h.app).replace(' ', "").replacen(before.replace(' ', "").trim_end(), "", 1);
        assert_eq!(typed, "endend", "only what was typed after the menu");
    }

    #[test]
    fn the_terminal_gets_the_focus_back_from_the_menu() {
        let mut h = Harness::new("recent-focus");
        let dirs = h.make_dirs(["a"]);
        h.wait_for_shell();
        let terminal = h.ctx.memory(|m| m.focused());
        h.open_menu(&dirs);
        h.frame(vec![]);
        assert_ne!(h.ctx.memory(|m| m.focused()), terminal);
        h.tap(Modifiers::NONE, Key::Escape);
        h.check_focus();
        assert_eq!(h.ctx.memory(|m| m.focused()), terminal);

        // A click elsewhere only closes the menu.
        h.open_menu(&dirs);
        let other = pos2(900.0, 600.0);
        h.click(other);
        assert!(h.app.directory_menu.is_none());
        assert_eq!(h.ids(), [[1]]);
        h.frame(vec![Event::Text("#".into())]);
        h.check_focus();

        h.open_menu(&dirs);
        h.tap(Modifiers::NONE, Key::Enter);
        h.wait_for_shell();
        h.check_focus();
    }

    #[test]
    fn clicks_do_not_reach_what_is_behind_the_menu() {
        let mut h = Harness::new("recent-clicks");
        let dirs = h.make_dirs(["a"]);
        h.rename("first");
        h.press(CMD, Key::T);
        h.rename("second");
        let first = h.row("first");
        let plus = h.bar_plus(2);
        h.open_menu(&dirs);
        h.click(plus);
        assert!(h.app.directory_menu.is_none());
        assert_eq!((h.ids().len(), h.active()), (2, (1, 0)));
        // The second click of a double click does nothing, and a later one works.
        h.click_again(plus);
        assert_eq!(h.ids().len(), 2);
        h.click(plus);
        assert_eq!(h.ids().len(), 3);

        // The same for an entry with a tab behind it.
        h.open_menu(&dirs);
        let entry = h.in_menu("a");
        assert!((entry.y - first.y).abs() < 30.0, "{entry:?} {first:?}");
        h.click(entry);
        assert_eq!((h.ids().len(), h.active()), (4, (3, 0)));
        h.click_again(entry);
        h.frame(vec![]);
        assert_eq!((h.ids().len(), h.active(), h.app.rename.is_none()), (4, (3, 0), true));

        // A double click on the button leaves the menu open.
        let button = h.open_directory_button();
        h.click(button);
        h.click_again(button);
        assert!(h.app.directory_menu.is_some());
        h.click(button);
        assert!(h.app.directory_menu.is_none(), "a later click closes it");
    }

    #[test]
    fn holding_the_shortcut_down_opens_only_the_menu() {
        let mut h = Harness::new("recent-hold");
        let dirs = h.make_dirs(["a"]);
        let opened = h.answer_dialog(None);
        h.app.model.recent_dirs = dirs.to_vec();
        for _ in 0..5 {
            h.press(CMD, Key::O);
        }
        assert!(h.app.directory_menu.is_some() && opened.get() == 0);
    }

    #[test]
    fn the_shortcut_for_the_menu_ends_a_rename_of_the_same_frame() {
        let mut h = Harness::new("recent-rename");
        let dirs = h.make_dirs(["a"]);
        h.app.model.recent_dirs = dirs.to_vec();
        h.frame(vec![key_event(CMD, Key::R), key_event(CMD, Key::O)]);
        assert!(h.app.directory_menu.is_some() && h.app.rename.is_none());
    }

    #[test]
    fn the_pointer_and_the_keys_select_in_the_menu() {
        let mut h = Harness::new("recent-select");
        let dirs = h.make_dirs(["a", "b", "c"]);
        h.open_menu(&dirs);
        let b = h.in_menu("b");
        h.frame(vec![Event::PointerMoved(b + vec2(5.0, 0.0))]);
        h.frame(vec![Event::PointerMoved(b)]);
        let c = h.in_menu("c");
        for pos in [c, b] {
            h.frame(vec![Event::PointerMoved(pos)]);
            let entries = h.fills.iter().filter(|r| r.width() > 300.0 && (25.0..60.0).contains(&r.height()));
            let entries = entries.filter(|r| r.contains(b) || r.contains(c)).count();
            assert_eq!(entries, 1, "one entry is selected");
        }
        h.frame(vec![]);
        // The pointer at rest leaves the selection alone.
        h.tap(Modifiers::NONE, Key::ArrowDown);
        h.frame(vec![]);
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!(h.active_dir(), dirs[2]);

        // Up from the first entry goes to the last one.
        h.open_menu(&dirs);
        h.tap(Modifiers::NONE, Key::ArrowUp);
        h.tap(Modifiers::NONE, Key::ArrowUp);
        let opened = h.answer_dialog(None);
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!(opened.get(), 1);
    }

    #[test]
    fn clearing_the_list_lasts() {
        let mut h = Harness::new("recent-clear");
        let dirs = h.make_dirs(["a", "b"]);
        h.open_menu(&dirs);
        h.tap(Modifiers::NONE, Key::ArrowUp);
        h.tap(Modifiers::NONE, Key::Enter);
        assert!(h.app.model.recent_dirs.is_empty() && h.app.directory_menu.is_none());
        let opened = h.answer_dialog(None);
        h.tap(CMD, Key::O);
        assert_eq!(opened.get(), 1);

        h.open_menu(&dirs);
        let clear = h.in_menu(t!("directories.clear"));
        h.click(clear);
        assert!(h.app.model.recent_dirs.is_empty());
        let mut h = h.restart();
        let opened = h.answer_dialog(None);
        h.tap(CMD, Key::O);
        assert!(opened.get() == 1 && h.app.directory_menu.is_none());
    }

    #[test]
    fn missing_directories_are_left_out_but_kept() {
        let mut h = Harness::new("recent-missing");
        let dirs = h.make_dirs(["a", "b"]);
        std::fs::remove_dir(&dirs[0]).unwrap();
        h.open_menu(&dirs);
        assert!(!h.shows("~/a") && h.shows("~/b"));

        // This one disappears while the menu shows.
        std::fs::remove_dir(&dirs[1]).unwrap();
        h.tap(Modifiers::NONE, Key::Enter);
        h.frame(vec![]);
        assert_eq!(h.ids(), [[1]]);
        assert!(h.app.error.as_ref().unwrap().contains(dirs[1].to_str().unwrap()));
        assert_eq!(h.app.model.recent_dirs, dirs);

        // With none left, the dialog opens directly.
        let opened = h.answer_dialog(None);
        h.tap(CMD, Key::O);
        assert!(opened.get() == 1 && h.app.directory_menu.is_none());
        let mut h = h.restart();
        assert_eq!(h.app.model.recent_dirs, dirs);
        h.make_dirs(["a"]);
        h.tap(CMD, Key::O);
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!(h.active_dir(), dirs[0]);
    }

    #[test]
    fn a_disk_that_hangs_does_not_block_the_menu() {
        let dirs = ["/fast", "/hangs", "/missing", "/also"].map(PathBuf::from);
        let start = Instant::now();
        let found = existing(&dirs, Duration::from_secs(1), |dir| {
            if dir == Path::new("/hangs") {
                std::thread::sleep(Duration::from_secs(20));
            }
            dir != Path::new("/missing")
        });
        assert_eq!(found, [dirs[0].clone(), dirs[3].clone()]);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_menu_fits_into_a_small_window() {
        let mut h = Harness::new("recent-small");
        let long = format!("{}/app", "a long name/".repeat(20));
        let dirs = h.make_dirs(["a", "b", "c", "d", &long]);
        h.window = vec2(260.0, 150.0);
        h.open_menu(&dirs);
        let window = Rect::from_min_size(Pos2::ZERO, h.window);
        // Every entry becomes visible when it is selected.
        for text in ["a", "b", "c", "d", "app", t!("directories.another"), t!("directories.clear")] {
            h.frame(vec![]);
            h.frame(vec![]);
            // Not below the title bar, which has the buttons of macOS.
            let entry = h.in_menu(text);
            assert!(window.contains(entry) && entry.y > 28.0, "{text}: {:?}", h.texts);
            if text == "app" {
                let path = h.texts.iter().find(|(t, _)| t.starts_with('…') && t.ends_with("/app"));
                let (_, rect) = path.unwrap_or_else(|| panic!("no path in {:?}", h.texts));
                assert!(window.contains_rect(*rect), "{rect:?}");
            }
            h.tap(Modifiers::NONE, Key::ArrowDown);
        }
        h.frame(vec![]);
        assert!(h.in_menu("a").y > 28.0, "back at the first entry");
        // So small that nothing fits.
        for size in [vec2(60.0, 40.0), vec2(10.0, 10.0)] {
            h.window = size;
            h.frame(vec![]);
            h.frame(vec![]);
        }
        h.tap(Modifiers::NONE, Key::Enter);
        assert_eq!(h.active_dir(), dirs[0]);
    }
}
