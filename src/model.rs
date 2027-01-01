//! Tab and agent state. Independent of the UI and the PTY.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::args::Args;

pub type TermId = u64;
pub type TabId = u64;
pub type SectionId = u64;

/// How long a restored pane waits for Claude Code to start.
const RESUME_TIMEOUT: Duration = Duration::from_secs(60);

/// How many of the last chosen directories are kept.
const RECENT_DIRS: usize = 5;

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

/// A session that was not resumed because of the arguments of its Claude Code.
#[derive(Debug, Clone, PartialEq)]
pub struct Unresumed {
    pub session: String,
    /// What the user can type to reopen it.
    pub command: String,
}

/// One terminal. The panes of a tab are shown side by side.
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
    /// How the Claude Code of `session` was started.
    pub args: Args,
    /// Process that `args` come from. None if they were restored.
    pub args_pid: Option<i32>,
    /// Set from a start that did not resume the session, until the user dismisses it or runs Claude Code.
    pub unresumed: Option<Unresumed>,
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
            args: Args::default(),
            args_pid: None,
            unresumed: None,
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
            if self.session.is_some() || self.attached.is_some() {
                self.unresumed = None;
            }
        } else if self.resuming.is_none_or(|at| at.elapsed() > RESUME_TIMEOUT) {
            self.resuming = None;
            self.session = None;
            self.args_pid = None;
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
pub struct Tab {
    pub id: TabId,
    /// Name set by the user. If None, auto_name is used.
    pub name: Option<String>,
    /// Name derived from the repository or directory.
    pub auto_name: String,
    pub panes: Vec<Pane>,
    pub active: usize,
    /// None if the tab is outside any section.
    pub section: Option<SectionId>,
}

impl Tab {
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.auto_name)
    }

    /// Name of the agent in one of the panes, in lists that do not show the tab.
    pub fn agent_name<'a>(&'a self, pane: &'a Pane) -> &'a str {
        pane.own_name().unwrap_or(self.label())
    }
}

/// A named group of tabs and other sections.
#[derive(Debug, Clone)]
pub struct Section {
    pub id: SectionId,
    pub name: String,
    /// The section that holds this one. Following the parents always ends, see `nest_section`.
    pub parent: Option<SectionId>,
    /// The sidebar hides what is in it.
    pub collapsed: bool,
}

/// A row of the tree of sections and tabs.
#[derive(Debug, Clone, Copy)]
pub enum Item<'a> {
    Section(&'a Section),
    /// The index is the one in `Model::tabs`.
    Tab(usize, &'a Tab),
}

#[derive(Debug, Default)]
pub struct Model {
    /// In the order of `tree`, so that indexes and steps follow what the sidebar shows.
    pub tabs: Vec<Tab>,
    /// Sections with the same parent are shown in this order.
    pub sections: Vec<Section>,
    pub active: usize,
    /// Agents that run outside our panes.
    pub others: Vec<OtherAgent>,
    /// The user hid the list of all agents.
    pub agents_collapsed: bool,
    /// Directories the user chose for new tabs, newest first. See `remember_dir`.
    pub recent_dirs: Vec<PathBuf>,
    next_tab: TabId,
    next_section: SectionId,
}

fn clean(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

impl Model {
    /// Puts a chosen directory at the top of the list, which holds each only once.
    pub fn remember_dir(&mut self, dir: PathBuf) {
        self.recent_dirs.retain(|d| *d != dir);
        self.recent_dirs.insert(0, dir);
        self.recent_dirs.truncate(RECENT_DIRS);
    }

    /// New terminal: creates a tab at the end of the section, or outside any, and puts the terminal in it.
    pub fn open_in_new_tab(&mut self, id: TermId, auto_name: &str, section: Option<SectionId>) {
        self.add_tab(Pane::new(id), auto_name, section);
        self.sort_tabs();
        self.focus(id);
    }

    /// Adds a tab after all others. The caller has to sort them.
    fn add_tab(&mut self, pane: Pane, auto_name: &str, section: Option<SectionId>) {
        self.next_tab += 1;
        let auto_name = auto_name.to_owned();
        self.tabs.push(Tab { id: self.next_tab, name: None, auto_name, panes: vec![pane], active: 0, section });
    }

    /// Puts the tabs in the order of `tree`. The active tab stays active.
    fn sort_tabs(&mut self) {
        let active = self.active_term();
        let shown = self.tree().into_iter().filter_map(|(_, item)| match item {
            Item::Tab(_, tab) => Some(tab.id),
            Item::Section(_) => None,
        });
        let shown: Vec<_> = shown.collect();
        self.tabs.sort_by_key(|tab| shown.iter().position(|&id| id == tab.id));
        if let Some(id) = active {
            self.focus(id);
        }
    }

    /// All sections and tabs from top to bottom, with their depth. At each level, sections come first.
    pub fn tree(&self) -> Vec<(usize, Item<'_>)> {
        let mut items = Vec::new();
        self.list(None, 0, true, &mut items);
        items
    }

    /// Like `tree`, but without what is in collapsed sections.
    pub fn visible_tree(&self) -> Vec<(usize, Item<'_>)> {
        let mut items = Vec::new();
        self.list(None, 0, false, &mut items);
        items
    }

    fn list<'a>(&'a self, parent: Option<SectionId>, depth: usize, all: bool, items: &mut Vec<(usize, Item<'a>)>) {
        for section in self.sections.iter().filter(|s| s.parent == parent) {
            items.push((depth, Item::Section(section)));
            if all || !section.collapsed {
                self.list(Some(section.id), depth + 1, all, items);
            }
        }
        let tabs = self.tabs.iter().enumerate().filter(|(_, tab)| tab.section == parent);
        items.extend(tabs.map(|(i, tab)| (depth, Item::Tab(i, tab))));
    }

    /// Adds an empty section after the others with the same parent.
    pub fn add_section(&mut self, parent: Option<SectionId>, name: &str) -> SectionId {
        self.next_section += 1;
        self.sections.push(Section { id: self.next_section, name: name.to_owned(), parent, collapsed: false });
        self.next_section
    }

    pub fn section(&self, id: SectionId) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// Puts an outermost section inside another one. Does nothing if that would form a loop.
    /// The sections must have no tabs yet, because this does not sort them.
    pub fn nest_section(&mut self, id: SectionId, parent: SectionId) {
        if self.is_within(Some(parent), id) {
            return;
        }
        if let Some(section) = self.sections.iter_mut().find(|s| s.id == id) {
            section.parent = Some(parent);
        }
    }

    /// Moves a tab into a section, or outside any, before the tab `before` there or else to the end.
    /// The active tab stays active. Does nothing if the tab or the section is gone.
    pub fn move_tab(&mut self, id: TabId, section: Option<SectionId>, before: Option<TabId>) {
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else { return };
        if before == Some(id) || section.is_some_and(|s| self.section(s).is_none()) {
            return;
        }
        let active = self.active_term();
        let mut tab = self.tabs.remove(from);
        tab.section = section;
        let to = self.tabs.iter().position(|t| Some(t.id) == before && t.section == section);
        self.tabs.insert(to.unwrap_or(self.tabs.len()), tab);
        if let Some(active) = active {
            self.focus(active);
        }
        self.sort_tabs();
    }

    /// Moves a section with everything in it, like `move_tab`. Does nothing if that would form a loop.
    pub fn move_section(&mut self, id: SectionId, parent: Option<SectionId>, before: Option<SectionId>) {
        let Some(from) = self.sections.iter().position(|s| s.id == id) else { return };
        if before == Some(id) || self.is_within(parent, id) || parent.is_some_and(|p| self.section(p).is_none()) {
            return;
        }
        let mut section = self.sections.remove(from);
        section.parent = parent;
        let to = self.sections.iter().position(|s| Some(s.id) == before && s.parent == parent);
        self.sections.insert(to.unwrap_or(self.sections.len()), section);
        self.sort_tabs();
    }

    /// Makes a pane the rightmost one of another tab, as wide as the panes there are on average.
    /// The active pane stays active. Does nothing if the pane or the tab is gone, or if it is in that tab already.
    pub fn move_pane(&mut self, id: TermId, to: TabId) {
        if self.tab(to).is_none() || self.tab_with(id).is_none_or(|tab| tab.id == to) {
            return;
        }
        let active = self.active_term();
        let Some(mut pane) = self.take_pane(id) else { return };
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == to) {
            pane.width = tab.panes.iter().map(|p| p.width).sum::<f32>() / tab.panes.len() as f32;
            tab.panes.push(pane);
        }
        if let Some(active) = active {
            self.focus(active);
        }
    }

    /// Moves a pane to a new tab at the end of the section, or outside any. The active pane stays active.
    /// A pane that is alone takes its tab along, which keeps the name of the tab.
    pub fn move_pane_to_new_tab(&mut self, id: TermId, auto_name: &str, section: Option<SectionId>) {
        let Some(tab) = self.tab_with(id) else { return };
        if tab.panes.len() == 1 {
            return self.move_tab(tab.id, section, None);
        }
        if section.is_some_and(|s| self.section(s).is_none()) {
            return;
        }
        let active = self.active_term();
        let Some(pane) = self.take_pane(id) else { return };
        self.add_tab(Pane { width: 1.0, ..pane }, auto_name, section);
        if let Some(active) = active {
            self.focus(active);
        }
        self.sort_tabs();
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// The tab that holds this pane.
    pub fn tab_with(&self, id: TermId) -> Option<&Tab> {
        self.find(id).map(|(t, _)| &self.tabs[t])
    }

    /// The tab shown after this one in the same section.
    pub fn tab_after(&self, id: TabId) -> Option<TabId> {
        let section = self.tab(id)?.section;
        self.tabs.iter().filter(|tab| tab.section == section).skip_while(|tab| tab.id != id).nth(1).map(|tab| tab.id)
    }

    /// The section shown after this one with the same parent.
    pub fn section_after(&self, id: SectionId) -> Option<SectionId> {
        let parent = self.section(id)?.parent;
        self.sections.iter().filter(|s| s.parent == parent).skip_while(|s| s.id != id).nth(1).map(|s| s.id)
    }

    /// Whether `inner` is this section or somewhere inside it.
    pub fn is_within(&self, mut inner: Option<SectionId>, id: SectionId) -> bool {
        while let Some(at) = inner {
            if at == id {
                return true;
            }
            inner = self.section(at).and_then(|s| s.parent);
        }
        false
    }

    /// Whether the active tab is in this section, at any depth.
    pub fn holds_active(&self, id: SectionId) -> bool {
        self.is_within(self.active_section(), id)
    }

    pub fn toggle_section(&mut self, id: SectionId) {
        if let Some(section) = self.sections.iter_mut().find(|s| s.id == id) {
            section.collapsed = !section.collapsed;
        }
    }

    /// Expands this section and those around it, so that the sidebar shows what is directly in it.
    pub fn expand_to(&mut self, mut id: Option<SectionId>) {
        while let Some(section) = self.sections.iter_mut().find(|s| Some(s.id) == id) {
            section.collapsed = false;
            id = section.parent;
        }
    }

    /// Removes a section. Its sections take its place, and its tabs move to the section around it.
    pub fn delete_section(&mut self, id: SectionId) {
        let Some(section) = self.section(id) else { return };
        let parent = section.parent;
        let (mut inside, mut sections): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.sections).into_iter().partition(|s| s.parent == Some(id));
        for section in &mut inside {
            section.parent = parent;
        }
        if let Some(at) = sections.iter().position(|s| s.id == id) {
            sections.splice(at..=at, inside);
        }
        self.sections = sections;
        for tab in self.tabs.iter_mut().filter(|tab| tab.section == Some(id)) {
            tab.section = parent;
        }
        self.sort_tabs();
    }

    /// An empty name keeps the previous one.
    pub fn rename_section(&mut self, id: SectionId, name: &str) {
        if let (Some(section), Some(name)) = (self.sections.iter_mut().find(|s| s.id == id), clean(name)) {
            section.name = name;
        }
    }

    /// The section of the active tab.
    pub fn active_section(&self) -> Option<SectionId> {
        self.tabs.get(self.active)?.section
    }

    /// The tabs directly in the section of the active tab, or outside any if it is in none, with their indexes.
    pub fn tabs_beside_active(&self) -> Vec<(usize, &Tab)> {
        let section = self.active_section();
        self.tabs.iter().enumerate().filter(|(_, tab)| tab.section == section).collect()
    }

    /// Splits the active pane and puts the new one on its right.
    pub fn split_active(&mut self, id: TermId) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            let current = &mut tab.panes[tab.active];
            current.width /= 2.0;
            let pane = Pane { width: current.width, ..Pane::new(id) };
            tab.active += 1;
            tab.panes.insert(tab.active, pane);
        }
    }

    /// Focuses the next or previous pane of the current tab.
    pub fn cycle_pane(&mut self, step: isize) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.active = (tab.active as isize + step).rem_euclid(tab.panes.len() as isize) as usize;
        }
    }

    /// Panes where Claude Code is running, with their tabs.
    pub fn agents(&self) -> impl Iterator<Item = (&Tab, &Pane)> {
        self.tabs.iter().flat_map(|tab| tab.panes.iter().filter(|p| p.agent).map(move |p| (tab, p)))
    }

    fn find(&self, id: TermId) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(t, tab)| tab.panes.iter().position(|p| p.id == id).map(|p| (t, p)))
    }

    pub fn pane_mut(&mut self, id: TermId) -> Option<&mut Pane> {
        let (t, p) = self.find(id)?;
        Some(&mut self.tabs[t].panes[p])
    }

    /// The pane that shows this background session, or is about to.
    pub fn attached_to(&self, job: &str) -> Option<TermId> {
        let shows = |p: &&Pane| p.attached.as_ref().is_some_and(|a| a.job.as_deref() == Some(job));
        self.tabs.iter().flat_map(|tab| &tab.panes).find(shows).map(|p| p.id)
    }

    pub fn active_pane(&self) -> Option<&Pane> {
        let tab = self.tabs.get(self.active)?;
        tab.panes.get(tab.active)
    }

    pub fn active_term(&self) -> Option<TermId> {
        self.active_pane().map(|t| t.id)
    }

    pub fn focus(&mut self, id: TermId) {
        if let Some((t, p)) = self.find(id) {
            self.active = t;
            self.tabs[t].active = p;
        }
    }

    pub fn set_auto_name(&mut self, id: TermId, name: String) {
        if let Some((t, p)) = self.find(id)
            && self.tabs[t].active == p
        {
            self.tabs[t].auto_name = name;
        }
    }

    /// An empty name restores the automatic one.
    pub fn rename_tab(&mut self, id: TabId, name: &str) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.name = clean(name);
        }
    }

    pub fn rename_agent(&mut self, id: TermId, name: &str) {
        if let Some(pane) = self.pane_mut(id) {
            pane.agent_name = clean(name);
        }
    }

    pub fn close(&mut self, id: TermId) {
        self.take_pane(id);
    }

    /// Removes a pane, and its tab if that was the last one.
    fn take_pane(&mut self, id: TermId) -> Option<Pane> {
        let (t, p) = self.find(id)?;
        let tab = &mut self.tabs[t];
        let pane = tab.panes.remove(p);
        if tab.active > p || (tab.active == tab.panes.len() && tab.active > 0) {
            tab.active -= 1;
        }
        if tab.panes.is_empty() {
            self.tabs.remove(t);
            if self.active > t || (self.active == self.tabs.len() && self.active > 0) {
                self.active -= 1;
            }
        }
        Some(pane)
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    pub fn cycle(&mut self, step: isize) {
        let n = self.tabs.len() as isize;
        if n > 0 {
            self.active = (self.active as isize + step).rem_euclid(n) as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(m: &Model) -> Vec<Vec<TermId>> {
        m.tabs.iter().map(|t| t.panes.iter().map(|p| p.id).collect()).collect()
    }

    #[test]
    fn lists_the_tabs_beside_the_active_one() {
        let mut m = Model::default();
        assert!(m.tabs_beside_active().is_empty());
        let outer = m.add_section(None, "outer");
        let inner = m.add_section(Some(outer), "inner");
        for (id, section) in [(1, None), (2, Some(outer)), (3, Some(inner)), (4, Some(outer)), (5, None)] {
            m.open_in_new_tab(id, "", section);
        }
        assert_eq!(ids(&m), [[3], [2], [4], [1], [5]]);
        let mut beside = |id| {
            m.focus(id);
            m.tabs_beside_active().into_iter().map(|(i, tab)| (i, tab.panes[0].id)).collect::<Vec<_>>()
        };
        assert_eq!(beside(3), [(0, 3)]);
        assert_eq!(beside(4), [(1, 2), (2, 4)]);
        assert_eq!(beside(1), [(3, 1), (4, 5)]);
    }

    #[test]
    fn new_terminal_creates_tab() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        m.open_in_new_tab(2, "b", None);
        assert_eq!(ids(&m), [vec![1], vec![2]]);
        assert_eq!(m.active_term(), Some(2));
    }

    #[test]
    fn splits_to_the_right_of_the_active_pane() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        m.split_active(2);
        m.focus(1);
        m.split_active(3);
        assert_eq!(ids(&m), [vec![1, 3, 2]]);
        assert_eq!(m.active_term(), Some(3));
        assert_eq!(m.tabs[0].panes.iter().map(|p| p.width).collect::<Vec<_>>(), [0.25, 0.25, 0.5]);
        m.cycle_pane(-2);
        assert_eq!(m.active_term(), Some(2));
        m.cycle_pane(1);
        assert_eq!(m.active_term(), Some(1));
    }

    #[test]
    fn a_resumed_session_is_kept_until_claude_exits() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        let pane = m.pane_mut(1).unwrap();
        (pane.session, pane.resuming) = (Some("s1".into()), Some(Instant::now()));
        // The shell is still starting.
        pane.set_session(None, None);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s1"));

        m.pane_mut(1).unwrap().agent = true;
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s1"));
        // /clear starts another session in the same process.
        m.pane_mut(1).unwrap().set_session(Some("s2".into()), None);
        assert_eq!(m.pane_mut(1).unwrap().session.as_deref(), Some("s2"));

        m.pane_mut(1).unwrap().agent = false;
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.pane_mut(1).unwrap().session, None);
    }

    #[test]
    fn a_pane_shows_a_background_session_until_claude_exits() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        let review = Attached { job: Some("aaaa1111".into()), name: Some("Review".into()) };
        let pane = m.pane_mut(1).unwrap();
        (pane.attached, pane.resuming) = (Some(review.clone()), Some(Instant::now()));
        // The shell is still starting.
        pane.set_session(None, None);
        assert_eq!(m.attached_to("aaaa1111"), Some(1));
        assert_eq!(m.attached_to("bbbb2222"), None);

        let pane = m.pane_mut(1).unwrap();
        pane.agent = true;
        pane.session = Some("s1".into());
        pane.set_session(None, Some(review));
        assert_eq!((pane.session.as_deref(), pane.agent_label()), (None, "Review"), "it must not be resumed");
        pane.agent_name = Some("mine".into());
        assert_eq!(pane.agent_label(), "mine");

        m.pane_mut(1).unwrap().agent = false;
        m.pane_mut(1).unwrap().set_session(None, None);
        assert_eq!(m.attached_to("aaaa1111"), None);
    }

    #[test]
    fn names_override_and_reset() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "repo", None);
        let tab = m.tabs[0].id;
        m.rename_tab(tab, " ログイン修正 ");
        m.set_auto_name(1, "other".into());
        assert_eq!(m.tabs[0].label(), "ログイン修正");
        m.rename_tab(tab, "  ");
        assert_eq!(m.tabs[0].label(), "other");

        m.rename_agent(1, "reviewer");
        assert_eq!(m.active_pane().unwrap().agent_label(), "reviewer");
    }

    /// The tree as text, with one space per level. Tabs show the ID of their first terminal.
    fn tree(m: &Model) -> Vec<String> {
        let text = |item| match item {
            Item::Section(section) => section.name.clone(),
            Item::Tab(i, tab) => {
                assert_eq!(m.tabs[i].id, tab.id);
                tab.panes[0].id.to_string()
            }
        };
        m.tree().into_iter().map(|(depth, item)| " ".repeat(depth) + &text(item)).collect()
    }

    #[test]
    fn tabs_follow_the_order_of_the_tree() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        let work = m.add_section(None, "work");
        let api = m.add_section(Some(work), "api");
        m.add_section(None, "empty");
        m.add_section(Some(work), "web");
        m.open_in_new_tab(2, "a", Some(work));
        assert_eq!((m.active_term(), m.active_section()), (Some(2), Some(work)));
        m.open_in_new_tab(3, "a", Some(api));
        m.open_in_new_tab(4, "a", None);
        m.open_in_new_tab(5, "a", Some(api));
        assert_eq!((m.active_term(), m.active_section()), (Some(5), Some(api)));
        assert_eq!(tree(&m), ["work", " api", "  3", "  5", " web", " 2", "empty", "1", "4"]);
        assert_eq!(ids(&m), [[3], [5], [2], [1], [4]]);

        m.select(2);
        assert_eq!(m.active_term(), Some(2));
        m.cycle(1);
        assert_eq!((m.active_term(), m.active_section()), (Some(1), None));
        m.close(3);
        m.close(5);
        assert_eq!(m.active_term(), Some(1));
        assert_eq!(tree(&m), ["work", " api", " web", " 2", "empty", "1", "4"], "empty sections stay");
    }

    #[test]
    fn collapsing_hides_rows_but_keeps_the_order_of_the_tabs() {
        let mut m = Model::default();
        let work = m.add_section(None, "work");
        let api = m.add_section(Some(work), "api");
        m.open_in_new_tab(1, "a", None);
        m.open_in_new_tab(2, "a", Some(work));
        m.open_in_new_tab(3, "a", Some(api));
        let all = tree(&m);
        let visible = |m: &Model| m.visible_tree().len();
        assert_eq!(visible(&m), all.len());
        m.toggle_section(api);
        assert_eq!(visible(&m), 4);
        m.toggle_section(work);
        assert_eq!(visible(&m), 2);
        assert_eq!((tree(&m), ids(&m)), (all, vec![vec![3], vec![2], vec![1]]));
        assert!(m.holds_active(work) && m.holds_active(api));
        m.cycle(1);
        assert_eq!(m.active_term(), Some(2));
        assert!(m.holds_active(work) && !m.holds_active(api));

        m.expand_to(Some(work));
        assert_eq!(visible(&m), 4, "what is in api stays hidden");
        m.toggle_section(work);
        m.expand_to(Some(api));
        assert_eq!(visible(&m), 5);
    }

    #[test]
    fn deleting_a_section_moves_its_contents_up() {
        let mut m = Model::default();
        let outer = m.add_section(None, "outer");
        let [a, b] = ["a", "b"].map(|name| m.add_section(Some(outer), name));
        let inner = m.add_section(Some(a), "inner");
        m.add_section(Some(inner), "deep");
        for (id, section) in [(1, Some(inner)), (2, Some(a)), (3, Some(b)), (4, Some(outer)), (5, None)] {
            m.open_in_new_tab(id, "a", section);
        }
        m.focus(2);
        m.delete_section(a);
        assert_eq!(tree(&m), ["outer", " inner", "  deep", "  1", " b", "  3", " 2", " 4", "5"]);
        assert_eq!(ids(&m), [[1], [3], [2], [4], [5]]);
        assert_eq!(m.active_term(), Some(2), "its index changed");
        m.delete_section(outer);
        assert_eq!(tree(&m), ["inner", " deep", " 1", "b", " 3", "2", "4", "5"]);
        assert_eq!((m.active_term(), m.active_section()), (Some(2), None));
    }

    #[test]
    fn moving_a_tab_keeps_the_active_one() {
        let mut m = Model::default();
        let [a, b] = ["a", "b"].map(|name| m.add_section(None, name));
        for (id, section) in [(1, Some(a)), (2, Some(a)), (3, Some(b)), (4, None), (5, None)] {
            m.open_in_new_tab(id, "x", section);
        }
        m.split_active(6);
        m.focus(5);
        // The IDs of these tabs are those of their first terminals.
        for active in [1, 4, 5] {
            m.focus(active);
            for (id, section, before, expected) in [
                (4, Some(a), None, ["a", " 1", " 2", " 4", "b", " 3", "5"]),
                (4, Some(a), Some(1), ["a", " 4", " 1", " 2", "b", " 3", "5"]),
                (4, Some(a), Some(2), ["a", " 1", " 4", " 2", "b", " 3", "5"]),
                (4, Some(a), Some(4), ["a", " 1", " 4", " 2", "b", " 3", "5"]),
                (4, Some(b), Some(1), ["a", " 1", " 2", "b", " 3", " 4", "5"]), // `before` is elsewhere.
                (4, Some(99), None, ["a", " 1", " 2", "b", " 3", " 4", "5"]),
                (99, None, None, ["a", " 1", " 2", "b", " 3", " 4", "5"]),
                (4, None, None, ["a", " 1", " 2", "b", " 3", "5", "4"]),
                (4, None, Some(5), ["a", " 1", " 2", "b", " 3", "4", "5"]),
            ] {
                m.move_tab(id, section, before);
                assert_eq!(tree(&m), expected, "{id} to {section:?} before {before:?}");
                assert_eq!(m.active_term(), Some(active));
            }
        }
        assert_eq!((m.tab_after(1), m.tab_after(2), m.tab_after(4), m.tab_after(5)), (Some(2), None, Some(5), None));
    }

    #[test]
    fn moving_a_pane_keeps_the_active_one() {
        // The panes 1, 2 and 3 are in a tab of the section `a`, 4 and 5 in one outside, and 6 in another one.
        let model = |active| {
            let mut m = Model::default();
            let a = m.add_section(None, "a");
            m.open_in_new_tab(1, "x", Some(a));
            m.split_active(2);
            m.split_active(3);
            m.open_in_new_tab(4, "x", None);
            m.split_active(5);
            m.open_in_new_tab(6, "x", None);
            for (id, width) in [(4, 3.0), (5, 1.0)] {
                m.pane_mut(id).unwrap().width = width;
            }
            m.focus(4);
            m.focus(active);
            m
        };
        for active in 1..=6 {
            let check = |m: &Model, expected: &[&[TermId]]| {
                assert_eq!(ids(m), expected);
                assert_eq!(m.active_term(), Some(active));
                assert!(m.tabs.iter().all(|tab| tab.active < tab.panes.len()));
            };
            for id in 1..=3 {
                let mut m = model(active);
                m.pane_mut(id).unwrap().agent_name = Some("helper".into());
                m.move_pane(id, m.tabs[1].id);
                let rest: Vec<_> = (1..=3).filter(|&other| other != id).collect();
                check(&m, &[&rest, &[4, 5, id], &[6]]);
                let pane = m.pane_mut(id).unwrap();
                assert_eq!((pane.width, pane.agent_name.as_deref()), (2.0, Some("helper")));
                if ![5, id].contains(&active) {
                    assert_eq!(m.tabs[1].active, 0, "the tab still remembers its pane");
                }
            }

            // The last pane of its tab.
            let mut m = model(active);
            m.move_pane(6, m.tabs[0].id);
            check(&m, &[&[1, 2, 3, 6], &[4, 5]]);

            let mut m = model(active);
            let a = m.tabs[0].section;
            m.move_pane_to_new_tab(4, "new", a);
            check(&m, &[&[1, 2, 3], &[4], &[5], &[6]]);
            assert_eq!((m.tabs[1].section, m.tabs[1].label(), m.tabs[1].panes[0].width), (a, "new", 1.0));
            m.move_pane_to_new_tab(1, "new", None);
            check(&m, &[&[2, 3], &[4], &[5], &[6], &[1]]);
            // A tab that moves as a whole keeps its name.
            let tab = m.tabs[1].id;
            m.rename_tab(tab, "mine");
            m.move_pane_to_new_tab(4, "new", None);
            check(&m, &[&[2, 3], &[5], &[6], &[1], &[4]]);
            assert_eq!((m.tabs[4].id, m.tabs[4].label(), m.tabs[4].section), (tab, "mine", None));

            // To where it is, and to or from what does not exist.
            let mut m = model(active);
            m.move_pane(1, m.tabs[0].id);
            m.move_pane(1, 99);
            m.move_pane(99, m.tabs[0].id);
            m.move_pane_to_new_tab(1, "new", Some(99));
            m.move_pane_to_new_tab(99, "new", None);
            check(&m, &[&[1, 2, 3], &[4, 5], &[6]]);
        }
    }

    #[test]
    fn a_section_moves_with_everything_in_it() {
        let mut m = Model::default();
        let [a, b, c] = ["a", "b", "c"].map(|name| m.add_section(None, name));
        let inner = m.add_section(Some(a), "in");
        for (id, section) in [(1, Some(inner)), (2, Some(a)), (3, Some(b)), (4, None)] {
            m.open_in_new_tab(id, "x", section);
        }
        m.focus(2);
        for (id, parent, before, expected) in [
            (a, None, None, ["b", " 3", "c", "a", " in", "  1", " 2", "4"]),
            (a, None, Some(c), ["b", " 3", "a", " in", "  1", " 2", "c", "4"]),
            (a, Some(b), None, ["b", " a", "  in", "   1", "  2", " 3", "c", "4"]),
            (c, Some(b), Some(a), ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
            // Into itself, or into what it contains.
            (b, Some(b), None, ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
            (b, Some(inner), None, ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
            (b, None, Some(b), ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
            (b, Some(99), None, ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
            (99, None, None, ["b", " c", " a", "  in", "   1", "  2", " 3", "4"]),
        ] {
            m.move_section(id, parent, before);
            assert_eq!(tree(&m), expected, "{id} to {parent:?} before {before:?}");
            assert_eq!(m.active_term(), Some(2));
        }
        assert_eq!((m.section_after(c), m.section_after(a), m.section_after(b)), (Some(a), None, None));
    }

    #[test]
    fn an_empty_name_keeps_the_name_of_a_section() {
        let mut m = Model::default();
        let id = m.add_section(None, "new");
        m.rename_section(id, " work ");
        m.rename_section(id, "  ");
        assert_eq!(m.section(id).unwrap().name, "work");
    }

    #[test]
    fn sections_never_form_a_loop() {
        let mut m = Model::default();
        let [a, b, c] = ["a", "b", "c"].map(|name| m.add_section(None, name));
        m.nest_section(a, a);
        m.nest_section(a, b);
        m.nest_section(b, c);
        m.nest_section(c, a);
        assert_eq!(tree(&m), ["c", " b", "  a"]);
    }

    #[test]
    fn the_last_chosen_directories_come_first() {
        let mut m = Model::default();
        for dir in ["/a", "/b", "/c", "/a", "/d", "/e", "/f", "/f/"] {
            m.remember_dir(dir.into());
        }
        assert_eq!(m.recent_dirs, ["/f", "/e", "/d", "/a", "/c"].map(PathBuf::from));
    }

    #[test]
    fn close_keeps_a_valid_selection() {
        let mut m = Model::default();
        m.open_in_new_tab(1, "a", None);
        m.split_active(2);
        m.open_in_new_tab(3, "b", None);
        m.close(3);
        assert_eq!(m.active_term(), Some(2));
        m.close(1);
        assert_eq!(m.active_term(), Some(2));
        m.close(2);
        assert_eq!(m.active_term(), None);
        assert!(m.tabs.is_empty());
    }
}
