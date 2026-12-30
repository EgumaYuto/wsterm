//! Workspace and agent state. Independent of the UI and the PTY.

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub type TermId = u64;
pub type WsId = u64;

/// How long a restored tab waits for Claude Code to start.
const RESUME_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct Tab {
    pub id: TermId,
    /// True only while Claude Code is running.
    pub agent: bool,
    /// Agent name set by the user. Kept when the agent restarts.
    pub agent_name: Option<String>,
    /// Terminal title set by the program (OSC 0/2).
    pub title: String,
    /// Last known working directory.
    pub cwd: Option<PathBuf>,
    /// Claude Code session running in this tab.
    pub session: Option<String>,
    /// When wsterm started resuming `session`. None once it runs.
    pub resuming: Option<Instant>,
}

impl Tab {
    fn new(id: TermId) -> Self {
        Self { id, ..Default::default() }
    }

    /// Records what runs in the foreground. `session` is the Claude Code session, if known.
    pub fn set_session(&mut self, session: Option<String>) {
        if self.agent {
            self.resuming = None;
            // The session can be unknown for a moment, such as right after Claude Code starts.
            self.session = session.or(self.session.take());
        } else if self.resuming.is_none_or(|at| at.elapsed() > RESUME_TIMEOUT) {
            self.resuming = None;
            self.session = None;
        }
    }

    pub fn agent_label(&self) -> &str {
        self.agent_name.as_deref().unwrap_or("Claude")
    }

    pub fn tab_label(&self) -> &str {
        if self.agent {
            self.agent_label()
        } else if self.title.is_empty() {
            "shell"
        } else {
            // Shell titles are usually paths, so show only the last part.
            self.title.rsplit('/').find(|s| !s.is_empty()).unwrap_or(&self.title)
        }
    }
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub id: WsId,
    /// Name set by the user. If None, auto_name is used.
    pub name: Option<String>,
    /// Name derived from the repository or directory.
    pub auto_name: String,
    pub tabs: Vec<Tab>,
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
    next_ws: WsId,
}

fn clean(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

impl Model {
    fn new_ws(&mut self, tab: Tab, auto_name: &str) -> Workspace {
        self.next_ws += 1;
        Workspace { id: self.next_ws, name: None, auto_name: auto_name.to_owned(), tabs: vec![tab], active: 0 }
    }

    /// New terminal: creates a workspace and puts the terminal in it.
    pub fn open_in_new_workspace(&mut self, id: TermId, auto_name: &str) {
        let ws = self.new_ws(Tab::new(id), auto_name);
        self.workspaces.push(ws);
        self.active = self.workspaces.len() - 1;
    }

    /// Adds a tab to the current workspace.
    pub fn open_in_active(&mut self, id: TermId) {
        if let Some(ws) = self.workspaces.get_mut(self.active) {
            ws.tabs.push(Tab::new(id));
            ws.active = ws.tabs.len() - 1;
        }
    }

    fn find(&self, id: TermId) -> Option<(usize, usize)> {
        self.workspaces.iter().enumerate().find_map(|(w, ws)| ws.tabs.iter().position(|t| t.id == id).map(|t| (w, t)))
    }

    pub fn tab_mut(&mut self, id: TermId) -> Option<&mut Tab> {
        let (w, t) = self.find(id)?;
        Some(&mut self.workspaces[w].tabs[t])
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let ws = self.workspaces.get(self.active)?;
        ws.tabs.get(ws.active)
    }

    pub fn active_term(&self) -> Option<TermId> {
        self.active_tab().map(|t| t.id)
    }

    pub fn focus(&mut self, id: TermId) {
        if let Some((w, t)) = self.find(id) {
            self.active = w;
            self.workspaces[w].active = t;
        }
    }

    /// Records that Claude Code started or stopped.
    ///
    /// If the terminal shares its workspace with other tabs, it moves to a new
    /// workspace of its own. If it is alone, it keeps the current workspace.
    /// A resumed agent also stays, because the user had it there.
    pub fn set_agent(&mut self, id: TermId, running: bool, auto_name: &str) {
        let Some((w, t)) = self.find(id) else { return };
        let started = running && !self.workspaces[w].tabs[t].agent;
        self.workspaces[w].tabs[t].agent = running;
        let resumed = self.workspaces[w].tabs[t].resuming.is_some();
        if !started || resumed || self.workspaces[w].tabs.len() == 1 {
            return;
        }
        let was_active = self.active_term() == Some(id);
        let ws = &mut self.workspaces[w];
        let tab = ws.tabs.remove(t);
        if ws.active > t || ws.active == ws.tabs.len() {
            ws.active -= 1;
        }
        let new = self.new_ws(tab, auto_name);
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
        if let Some(tab) = self.tab_mut(id) {
            tab.agent_name = clean(name);
        }
    }

    pub fn close(&mut self, id: TermId) {
        let Some((w, t)) = self.find(id) else { return };
        let ws = &mut self.workspaces[w];
        ws.tabs.remove(t);
        if ws.active > t || (ws.active == ws.tabs.len() && ws.active > 0) {
            ws.active -= 1;
        }
        if ws.tabs.is_empty() {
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
        m.workspaces.iter().map(|w| w.tabs.iter().map(|t| t.id).collect()).collect()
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
    fn agent_alone_reuses_workspace() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.set_agent(1, true, "a");
        assert_eq!(ids(&m), [vec![1]]);
        assert!(m.active_tab().unwrap().agent);
    }

    #[test]
    fn agent_sharing_a_workspace_gets_its_own() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.open_in_active(2);
        m.open_in_active(3);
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
        m.open_in_active(2);
        let tab = m.tab_mut(1).unwrap();
        (tab.session, tab.resuming) = (Some("s1".into()), Some(Instant::now()));
        // The shell is still starting.
        m.set_agent(1, false, "a");
        m.tab_mut(1).unwrap().set_session(None);
        assert_eq!(m.tab_mut(1).unwrap().session.as_deref(), Some("s1"));

        m.set_agent(1, true, "a");
        m.tab_mut(1).unwrap().set_session(None);
        assert_eq!(ids(&m), [vec![1, 2]]);
        assert_eq!(m.tab_mut(1).unwrap().session.as_deref(), Some("s1"));
        // /clear starts another session in the same process.
        m.tab_mut(1).unwrap().set_session(Some("s2".into()));
        assert_eq!(m.tab_mut(1).unwrap().session.as_deref(), Some("s2"));

        m.set_agent(1, false, "a");
        m.tab_mut(1).unwrap().set_session(None);
        assert_eq!(m.tab_mut(1).unwrap().session, None);
    }

    #[test]
    fn background_agent_does_not_steal_focus() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.open_in_active(2);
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
        assert_eq!(m.active_tab().unwrap().agent_label(), "reviewer");
    }

    #[test]
    fn close_keeps_a_valid_selection() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.open_in_active(2);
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
