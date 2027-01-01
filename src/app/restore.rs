//! Saving the tabs, reopening them at the next start, and reopening sessions of Claude Code.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;

use super::App;
use super::command::Destination;
use crate::args::Args;
use crate::i18n::t;
use crate::model::{Attached, SectionId, TermId, Unresumed};
use crate::process;
use crate::state::{State, Store};

/// The saved state on disk, if this instance owns it.
#[derive(Default)]
pub struct Storage {
    /// None if another cabostty is using the state; then nothing is restored or saved.
    store: Option<Store>,
}

impl Storage {
    /// Takes the state unless another cabostty is using it. Empty if there is nothing to restore.
    fn load(&mut self, home: Option<&Path>) -> Result<State, String> {
        let Some(home) = home else { return Ok(State::default()) };
        let state = Store::open(&Store::dir_in(home)).and_then(|store| match store {
            Some(store) => self.store.insert(store).load(),
            None => Ok(State::default()),
        });
        state.map_err(|e| t!("error.restore", error = e))
    }

    pub fn owned(&self) -> bool {
        self.store.is_some()
    }

    fn save(&mut self, state: State) -> Result<(), String> {
        let Some(store) = &mut self.store else { return Ok(()) };
        store.save(state).map_err(|e| t!("error.save", error = e))
    }
}

impl App {
    /// Reopens the previous tabs. Shells start fresh, and Claude Code resumes its sessions.
    pub(super) fn restore(&mut self, ctx: &egui::Context) {
        let state = self.storage.load(self.paths.home.as_deref()).unwrap_or_else(|e| {
            self.error = Some(e);
            State::default()
        });
        self.zoom = state.zoom;
        self.model.agents_collapsed = state.agents_collapsed;
        // From the oldest, because each goes to the top.
        for dir in state.recent_dirs.into_iter().rev() {
            self.model.remember_dir(dir);
        }
        let sections: Vec<SectionId> = state
            .sections
            .iter()
            .map(|saved| {
                let id = self.model.add_section(None, t!("sidebar.new_section"));
                self.model.rename_section(id, &saved.name);
                if saved.collapsed {
                    self.model.toggle_section(id);
                }
                id
            })
            .collect();
        // A parent that does not exist or forms a loop leaves the section outside.
        for (&id, saved) in sections.iter().zip(&state.sections) {
            if let Some(&parent) = saved.parent.and_then(|i| sections.get(i)) {
                self.model.nest_section(id, parent);
            }
        }
        let mut active = None;
        for (i, saved) in state.tabs.into_iter().enumerate() {
            let section = saved.section.and_then(|i| sections.get(i)).copied();
            let mut opened = Vec::new();
            let mut widths = Vec::new();
            for pane in saved.panes {
                let (cwd, exists) = remaining_dir(pane.cwd);
                let id = if opened.is_empty() {
                    self.open_tab(ctx, cwd, Destination::In(section))
                } else {
                    self.split(ctx, cwd)
                };
                if let Some(id) = id {
                    self.model.rename_agent(id, pane.agent_name.as_deref().unwrap_or_default());
                    opened.push(id);
                    widths.push((id, pane.width));
                    // Claude Code finds a session only from the directory it belongs to.
                    if self.config.style.claude.resume && exists {
                        self.resume(id, pane.session, pane.args);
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
            let tab = &mut self.model.tabs[self.model.active];
            tab.name = saved.name;
            if let Some(dir) = &tab.panes[tab.active].cwd {
                tab.auto_name = process::auto_name(dir);
            }
            if i == state.active {
                active = Some(id);
            }
        }
        self.model.select(0);
        // Not by index, because sections can change the order of the tabs.
        if let Some(id) = active {
            self.model.focus(id);
        }
    }

    /// Types the command into the shell, so that aliases work and the shell remains after Claude Code exits.
    /// Only tells how to resume the session if it had arguments that cannot be repeated.
    fn resume(&mut self, id: TermId, session: Option<String>, args: Args) {
        let Some((dir, session)) = self.paths.claude.as_deref().zip(session) else { return };
        let args = args.check();
        let repeat: &[String] = if let Args::Repeat(args) = &args { args } else { &[] };
        let Some(command) = process::resume_command_in(dir, &session, repeat) else { return };
        let (Some(pane), Some(s)) = (self.model.pane_mut(id), self.sessions.get(&id)) else { return };
        if args == Args::Other {
            pane.unresumed = Some(Unresumed { session, command });
            return;
        }
        s.run(&command);
        pane.session = Some(session);
        pane.args = args;
        pane.resuming = Some(Instant::now());
    }

    /// Shows a background session in a new tab, or selects the pane that shows it already.
    pub(super) fn attach(&mut self, ctx: &egui::Context, job: &str) {
        let Some(command) = process::attach_command(job) else { return };
        // The list may be out of date: the session can have ended, or have been opened by hand.
        self.poll_processes();
        if let Some(id) = self.model.attached_to(job) {
            self.model.focus(id);
            return;
        }
        let Some(agent) = self.model.others.iter().find(|a| a.job.as_deref() == Some(job)) else { return };
        let attached = Attached { job: agent.job.clone(), name: Some(agent.label.clone()) };
        let (cwd, _) = remaining_dir(agent.cwd.clone());
        let Some(id) = self.open_tab(ctx, cwd, Destination::In(None)) else { return };
        if let (Some(pane), Some(s)) = (self.model.pane_mut(id), self.sessions.get(&id)) {
            s.run(&command);
            pane.attached = Some(attached);
            pane.resuming = Some(Instant::now());
        }
    }

    pub(super) fn save(&mut self) {
        // Keep the previous state if we are empty only because no shell could start.
        if self.model.tabs.is_empty() && !self.opened {
            return;
        }
        if let Err(e) = self.storage.save(State::capture(&self.model, self.zoom)) {
            self.error = Some(e);
        }
    }
}

/// Where the first tab opens when there is nothing to restore: `~/.cabostty/ws`, created if missing.
pub fn first_dir(home: &Path) -> PathBuf {
    let dir = home.join(".cabostty/ws");
    if std::fs::create_dir_all(&dir).is_ok() { dir } else { home.to_owned() }
}

/// Where to reopen a pane, and whether that is the saved directory.
/// If the directory is gone, uses its closest remaining parent.
fn remaining_dir(saved: Option<PathBuf>) -> (Option<PathBuf>, bool) {
    let exists = saved.as_ref().is_some_and(|d| d.is_dir());
    (saved.and_then(|d| d.ancestors().find(|p| p.is_dir()).map(PathBuf::from)), exists)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_directory_becomes_its_closest_remaining_parent() {
        let dir = std::env::temp_dir().join(format!("cabostty-restore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(remaining_dir(Some(dir.clone())), (Some(dir.clone()), true));
        assert_eq!(remaining_dir(Some(dir.join("gone/deeper"))), (Some(dir.clone()), false));
        assert_eq!(remaining_dir(None), (None, false));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
