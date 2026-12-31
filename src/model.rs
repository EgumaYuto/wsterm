//! Workspace and agent state. Independent of the UI and the PTY.

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub type TermId = u64;
pub type WsId = u64;

/// How long a restored pane waits for Claude Code to start.
const RESUME_TIMEOUT: Duration = Duration::from_secs(60);

/// What Claude Code is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Working,
    /// Needs an answer from the user, such as a permission.
    Waiting,
    Idle,
}

/// Where a Claude Code runs that is in none of our panes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// In the background, as with `claude --bg`.
    Background,
    /// In another terminal app.
    Terminal,
}

/// A Claude Code that runs outside our panes.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherAgent {
    pub label: String,
    pub status: Option<Status>,
    pub place: Place,
    /// ID to open the session with. None if it cannot be opened in a pane.
    pub job: Option<String>,
    pub cwd: Option<PathBuf>,
}

/// A background session that a pane shows. It runs outside the pane and outlives it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attached {
    pub job: Option<String>,
    pub name: Option<String>,
}

/// One terminal. The panes of a workspace are shown side by side.
#[derive(Debug, Clone)]
pub struct Pane {
    pub id: TermId,
    /// True only while Claude Code is running.
    pub agent: bool,
    /// Agent name set by the user. Kept when the agent restarts.
    pub agent_name: Option<String>,
    /// Terminal title set by the program (OSC 0/2).
    pub title: String,
    /// Last known working directory.
    pub cwd: Option<PathBuf>,
    /// Claude Code session running in this pane.
    pub session: Option<String>,
    /// Background session shown in this pane, or about to be while `resuming` is set.
    pub attached: Option<Attached>,
    /// None if Claude Code is not running or does not tell.
    pub status: Option<Status>,
    /// When cabostty started resuming `session` or opening `attached`. None once Claude Code runs.
    pub resuming: Option<Instant>,
    /// Share of the width, relative to the other panes.
    pub width: f32,
}

impl Pane {
    fn new(id: TermId) -> Self {
        Self {
            id,
            agent: false,
            agent_name: None,
            title: String::new(),
            cwd: None,
            session: None,
            attached: None,
            status: None,
            resuming: None,
            width: 1.0,
        }
    }

    /// Records what runs in the foreground. `session` is the Claude Code session, if known, and `attached`
    /// the background session it shows instead of one of its own.
    pub fn set_session(&mut self, session: Option<String>, attached: Option<Attached>) {
        if self.agent {
            self.resuming = None;
            // The session can be unknown for a moment, such as right after Claude Code starts.
            // An attached one must not be resumed, because it still runs.
            self.session = if attached.is_some() { None } else { session.or(self.session.take()) };
            self.attached = attached;
        } else if self.resuming.is_none_or(|at| at.elapsed() > RESUME_TIMEOUT) {
            self.resuming = None;
            self.session = None;
            self.attached = None;
        }
    }

    /// Name set by the user, or else the one of the background session it shows.
    pub fn own_name(&self) -> Option<&str> {
        self.agent_name.as_deref().or_else(|| self.attached.as_ref()?.name.as_deref())
    }

    pub fn agent_label(&self) -> &str {
        self.own_name().unwrap_or("Claude")
    }
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub id: WsId,
    /// Name set by the user. If None, auto_name is used.
    pub name: Option<String>,
    /// Name derived from the repository or directory.
    pub auto_name: String,
    pub panes: Vec<Pane>,
    pub active: usize,
}

impl Workspace {
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.auto_name)
    }
}

#[derive(Debug, Default)]
pub struct Model {
    pub workspaces: Vec<Workspace>,
    pub active: usize,
    /// Agents that run outside our panes.
    pub others: Vec<OtherAgent>,
    /// The user hid the list of the other agents.
    pub others_collapsed: bool,
    next_ws: WsId,
}

fn clean(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

impl Model {
    fn new_ws(&mut self, pane: Pane, auto_name: &str) -> Workspace {
        self.next_ws += 1;
        Workspace { id: self.next_ws, name: None, auto_name: auto_name.to_owned(), panes: vec![pane], active: 0 }
    }

    /// New terminal: creates a workspace and puts the terminal in it.
    pub fn open_in_new_workspace(&mut self, id: TermId, auto_name: &str) {
        let ws = self.new_ws(Pane::new(id), auto_name);
        self.workspaces.push(ws);
        self.active = self.workspaces.len() - 1;
    }

    /// Splits the active pane and puts the new one on its right.
    pub fn split_active(&mut self, id: TermId) {
        if let Some(ws) = self.workspaces.get_mut(self.active) {
            let current = &mut ws.panes[ws.active];
            current.width /= 2.0;
            let pane = Pane { width: current.width, ..Pane::new(id) };
            ws.active += 1;
            ws.panes.insert(ws.active, pane);
        }
    }

    /// Focuses the next or previous pane of the current workspace.
    pub fn cycle_pane(&mut self, step: isize) {
        if let Some(ws) = self.workspaces.get_mut(self.active) {
            ws.active = (ws.active as isize + step).rem_euclid(ws.panes.len() as isize) as usize;
        }
    }

    /// Panes where Claude Code is running, with their workspaces.
    pub fn agents(&self) -> impl Iterator<Item = (&Workspace, &Pane)> {
        self.workspaces.iter().flat_map(|ws| ws.panes.iter().filter(|p| p.agent).map(move |p| (ws, p)))
    }

    fn find(&self, id: TermId) -> Option<(usize, usize)> {
        self.workspaces.iter().enumerate().find_map(|(w, ws)| ws.panes.iter().position(|t| t.id == id).map(|t| (w, t)))
    }

    pub fn pane_mut(&mut self, id: TermId) -> Option<&mut Pane> {
        let (w, t) = self.find(id)?;
        Some(&mut self.workspaces[w].panes[t])
    }

    /// The pane that shows this background session, or is about to.
    pub fn attached_to(&self, job: &str) -> Option<TermId> {
        let shows = |p: &&Pane| p.attached.as_ref().is_some_and(|a| a.job.as_deref() == Some(job));
        self.workspaces.iter().flat_map(|ws| &ws.panes).find(shows).map(|p| p.id)
    }

    pub fn active_pane(&self) -> Option<&Pane> {
        let ws = self.workspaces.get(self.active)?;
        ws.panes.get(ws.active)
    }

    pub fn active_term(&self) -> Option<TermId> {
        self.active_pane().map(|t| t.id)
    }

    pub fn focus(&mut self, id: TermId) {
        if let Some((w, t)) = self.find(id) {
            self.active = w;
            self.workspaces[w].active = t;
        }
    }

    /// Records that Claude Code started or stopped.
    ///
    /// If the terminal shares its workspace with other panes, it moves to a new
    /// workspace of its own. If it is alone, it keeps the current workspace.
    /// A resumed agent also stays, because the user had it there.
    pub fn set_agent(&mut self, id: TermId, running: bool, auto_name: &str) {
        let Some((w, t)) = self.find(id) else { return };
        let started = running && !self.workspaces[w].panes[t].agent;
        self.workspaces[w].panes[t].agent = running;
        let resumed = self.workspaces[w].panes[t].resuming.is_some();
        if !started || resumed || self.workspaces[w].panes.len() == 1 {
            return;
        }
        let was_active = self.active_term() == Some(id);
        let ws = &mut self.workspaces[w];
        let pane = ws.panes.remove(t);
        if ws.active > t || ws.active == ws.panes.len() {
            ws.active -= 1;
        }
        let new = self.new_ws(Pane { width: 1.0, ..pane }, auto_name);
        self.workspaces.insert(w + 1, new);
        if was_active {
            self.active = w + 1;
        } else if self.active > w {
            self.active += 1;
        }
    }

    pub fn set_auto_name(&mut self, id: TermId, name: String) {
        if let Some((w, t)) = self.find(id)
            && self.workspaces[w].active == t
        {
            self.workspaces[w].auto_name = name;
        }
    }

    /// An empty name restores the automatic one.
    pub fn rename_workspace(&mut self, id: WsId, name: &str) {
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == id) {
            ws.name = clean(name);
        }
    }

    pub fn rename_agent(&mut self, id: TermId, name: &str) {
        if let Some(pane) = self.pane_mut(id) {
            pane.agent_name = clean(name);
        }
    }

    pub fn close(&mut self, id: TermId) {
        let Some((w, t)) = self.find(id) else { return };
        let ws = &mut self.workspaces[w];
        ws.panes.remove(t);
        if ws.active > t || (ws.active == ws.panes.len() && ws.active > 0) {
            ws.active -= 1;
        }
        if ws.panes.is_empty() {
            self.workspaces.remove(w);
            if self.active > w || (self.active == self.workspaces.len() && self.active > 0) {
                self.active -= 1;
            }
        }
    }

    pub fn select(&mut self, index: usize) {
        if index < self.workspaces.len() {
            self.active = index;
        }
    }

    pub fn cycle(&mut self, step: isize) {
        let n = self.workspaces.len() as isize;
        if n > 0 {
            self.active = (self.active as isize + step).rem_euclid(n) as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(m: &Model) -> Vec<Vec<TermId>> {
        m.workspaces.iter().map(|w| w.panes.iter().map(|t| t.id).collect()).collect()
    }

    #[test]
    fn new_terminal_creates_workspace() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.open_in_new_workspace(2, "b");
        assert_eq!(ids(&m), [vec![1], vec![2]]);
        assert_eq!(m.active_term(), Some(2));
    }

    #[test]
    fn splits_to_the_right_of_the_active_pane() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        m.focus(1);
        m.split_active(3);
        assert_eq!(ids(&m), [vec![1, 3, 2]]);
        assert_eq!(m.active_term(), Some(3));
        assert_eq!(m.workspaces[0].panes.iter().map(|p| p.width).collect::<Vec<_>>(), [0.25, 0.25, 0.5]);
        m.cycle_pane(-2);
        assert_eq!(m.active_term(), Some(2));
        m.cycle_pane(1);
        assert_eq!(m.active_term(), Some(1));
    }

    #[test]
    fn agent_alone_reuses_workspace() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.set_agent(1, true, "a");
        assert_eq!(ids(&m), [vec![1]]);
        assert!(m.active_pane().unwrap().agent);
    }

    #[test]
    fn agent_sharing_a_workspace_gets_its_own() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        m.split_active(3);
        m.open_in_new_workspace(4, "b");
        m.focus(2);
        m.set_agent(2, true, "repo");
        assert_eq!(ids(&m), [vec![1, 3], vec![2], vec![4]]);
        assert_eq!(m.active_term(), Some(2));
        assert_eq!(m.workspaces[1].label(), "repo");
        // Repeated notifications while it runs do not add workspaces.
        m.set_agent(2, true, "repo");
        assert_eq!(m.workspaces.len(), 3);
    }

    #[test]
    fn resumed_agent_stays_in_its_workspace() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        let pane = m.pane_mut(1).unwrap();
        (pane.session, pane.resuming) = (Some("s1".into()), Some(Instant::now()));
        // The shell is still starting.
        m.set_agent(1, false, "a");
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s1"));

        m.set_agent(1, true, "a");
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(ids(&m), [vec![1, 2]]);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s1"));
        // /clear starts another session in the same process.
        m.pane_mut(1).unwrap().set_session(Some("s2".into()), None);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s2"));

        m.set_agent(1, false, "a");
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.pane_mut(1).unwrap().session, None);
    }

    #[test]
    fn a_pane_shows_a_background_session_until_claude_exits() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        let review = Attached { job: Some("aaaa1111".into()), name: Some("Review".into()) };
        let pane = m.pane_mut(1).unwrap();
        (pane.attached, pane.resuming) = (Some(review.clone()), Some(Instant::now()));
        // The shell is still starting.
        pane.set_session(None, None);
        assert_eq!(m.attached_to("aaaa1111"), Some(1));
        assert_eq!(m.attached_to("bbbb2222"), None);

        m.set_agent(1, true, "a");
        let pane = m.pane_mut(1).unwrap();
        pane.session = Some("s1".into());
        pane.set_session(None, Some(review));
        assert_eq!((pane.session.as_deref(), pane.agent_label()), (None, "Review"), "it must not be resumed");
        pane.agent_name = Some("mine".into());
        assert_eq!(pane.agent_label(), "mine");

        m.set_agent(1, false, "a");
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.attached_to("aaaa1111"), None);
    }

    #[test]
    fn background_agent_does_not_steal_focus() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        m.open_in_new_workspace(3, "b");
        m.set_agent(1, true, "a");
        assert_eq!(m.active_term(), Some(3));
        m.focus(2);
        assert_eq!(m.active_term(), Some(2));
    }

    #[test]
    fn names_override_and_reset() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "repo");
        let ws = m.workspaces[0].id;
        m.rename_workspace(ws, " ログイン修正 ");
        m.set_auto_name(1, "other".into());
        assert_eq!(m.workspaces[0].label(), "ログイン修正");
        m.rename_workspace(ws, "  ");
        assert_eq!(m.workspaces[0].label(), "other");

        m.set_agent(1, true, "");
        m.rename_agent(1, "reviewer");
        m.set_agent(1, false, "");
        m.set_agent(1, true, "");
        assert_eq!(m.active_pane().unwrap().agent_label(), "reviewer");
    }

    #[test]
    fn close_keeps_a_valid_selection() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        m.open_in_new_workspace(3, "b");
        m.close(3);
        assert_eq!(m.active_term(), Some(2));
        m.close(1);
        assert_eq!(m.active_term(), Some(2));
        m.close(2);
        assert_eq!(m.active_term(), None);
        assert!(m.workspaces.is_empty());
    }
}
