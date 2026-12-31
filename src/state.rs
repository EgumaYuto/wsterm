//! Saves and restores workspaces.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::Model;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub workspaces: Vec<SavedWorkspace>,
    pub active: usize,
    /// Offset from the configured font size (⌘+ / ⌘-).
    pub zoom: f32,
    /// The list of agents outside cabostty is collapsed.
    pub others_collapsed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWorkspace {
    pub name: Option<String>,
    /// Called tabs until 0.1.9.
    #[serde(rename = "tabs")]
    pub panes: Vec<SavedPane>,
    pub active: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPane {
    pub cwd: Option<PathBuf>,
    pub agent_name: Option<String>,
    /// Claude Code session to resume.
    pub session: Option<String>,
    #[serde(default = "full_width")]
    pub width: f32,
}

fn full_width() -> f32 {
    1.0
}

impl State {
    pub fn capture(model: &Model, zoom: f32) -> Self {
        let workspaces = model.workspaces.iter().map(|ws| SavedWorkspace {
            name: ws.name.clone(),
            panes: ws
                .panes
                .iter()
                .map(|t| SavedPane {
                    cwd: t.cwd.clone(),
                    agent_name: t.agent_name.clone(),
                    session: t.session.clone(),
                    width: t.width,
                })
                .collect(),
            active: ws.active,
        });
        Self { workspaces: workspaces.collect(), active: model.active, zoom, others_collapsed: model.others_collapsed }
    }
}

/// Copies the settings and state from when the app was called wsterm, unless there are new ones already.
pub fn import_from_wsterm(home: &Path) -> io::Result<()> {
    for (dir, file) in [(".config", "config.toml"), ("Library/Application Support", "state.json")] {
        let (old, new) = (home.join(dir).join("wsterm").join(file), home.join(dir).join("cabostty").join(file));
        if old.exists() && !new.exists() {
            fs::create_dir_all(new.parent().unwrap())?;
            fs::copy(old, new)?;
        }
    }
    Ok(())
}

/// Where state is stored. Only the process holding the lock reads and writes it.
pub struct Store {
    dir: PathBuf,
    saved: Option<State>,
    /// The file could not be read and is still there. Never overwrite it, since it may hold the user's workspaces.
    unreadable: bool,
    lock: File,
}

impl Store {
    pub fn dir_in(home: &Path) -> PathBuf {
        home.join("Library/Application Support/cabostty")
    }

    /// Returns None if another cabostty is using it.
    pub fn open(dir: &Path) -> io::Result<Option<Self>> {
        fs::create_dir_all(dir)?;
        let lock = File::create(dir.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { dir: dir.to_owned(), saved: None, unreadable: false, lock })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    /// Moves a broken file to state.json.broken so that it is not lost to an overwrite.
    /// If the file cannot be read or moved, `save` leaves it alone.
    pub fn load(&mut self) -> io::Result<State> {
        let bytes = match fs::read(self.path()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => {
                self.unreadable = true;
                return Err(e);
            }
            Ok(bytes) => bytes,
        };
        serde_json::from_slice(&bytes).map_err(|e| {
            self.unreadable = fs::rename(self.path(), self.dir.join("state.json.broken")).is_err();
            e.into()
        })
    }

    /// Writes only when something changed. Writes to a temporary file and renames it, so a crash cannot corrupt it.
    pub fn save(&mut self, state: State) -> io::Result<()> {
        if self.unreadable || self.saved.as_ref() == Some(&state) {
            return Ok(());
        }
        let tmp = self.dir.join("state.json.tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(&state)?)?;
        file.sync_all()?;
        fs::rename(tmp, self.path())?;
        self.saved = Some(state);
        Ok(())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Closing the file is not enough: a child being spawned right now may still hold a copy of it.
        let _ = self.lock.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cabostty-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trip() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.split_active(2);
        m.open_in_new_workspace(3, "b");
        m.rename_workspace(m.workspaces[0].id, "ログイン修正");
        m.rename_agent(2, "レビュー担当");
        m.pane_mut(2).unwrap().cwd = Some("/tmp".into());
        m.pane_mut(2).unwrap().session = Some("s".into());
        m.select(0);
        m.others_collapsed = true;
        let state = State::capture(&m, 2.0);
        assert!(state.others_collapsed);
        assert_eq!(state.workspaces[0].panes[1].cwd.as_deref(), Some(Path::new("/tmp")));
        assert_eq!(state.workspaces[0].panes[1].session.as_deref(), Some("s"));

        let dir = temp("round-trip");
        let mut store = Store::open(&dir).unwrap().unwrap();
        assert_eq!(store.load().unwrap(), State::default());
        store.save(state.clone()).unwrap();
        assert!(Store::open(&dir).unwrap().is_none(), "a second instance must not get it");
        drop(store);
        assert_eq!(Store::open(&dir).unwrap().unwrap().load().unwrap(), state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_state_from_before_panes() {
        let json = r#"{"workspaces":[{"tabs":[{"cwd":"/a"},{"cwd":"/b"}],"active":1}]}"#;
        let state: State = serde_json::from_str(json).unwrap();
        assert_eq!(state.workspaces[0].panes.iter().map(|p| p.width).collect::<Vec<_>>(), [1.0, 1.0]);
        assert!(!state.others_collapsed);
    }

    #[test]
    fn broken_file_is_kept() {
        let dir = temp("broken");
        let mut store = Store::open(&dir).unwrap().unwrap();
        fs::write(dir.join("state.json"), "{oops").unwrap();
        assert!(store.load().is_err());
        assert_eq!(fs::read_to_string(dir.join("state.json.broken")).unwrap(), "{oops");
        assert_eq!(store.load().unwrap(), State::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_overwritten() {
        let dir = temp("unreadable");
        let mut store = Store::open(&dir).unwrap().unwrap();
        let file = dir.join("state.json");
        fs::write(&file, "{}").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(store.load().unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        store.save(State { zoom: 1.0, ..State::default() }).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_that_cannot_be_moved_is_not_overwritten() {
        let dir = temp("unmovable");
        let mut store = Store::open(&dir).unwrap().unwrap();
        fs::write(dir.join("state.json"), "{oops").unwrap();
        // A file cannot replace a directory.
        fs::create_dir(dir.join("state.json.broken")).unwrap();
        assert!(store.load().is_err());
        store.save(State::default()).unwrap();
        assert_eq!(fs::read_to_string(dir.join("state.json")).unwrap(), "{oops");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_from_wsterm_once() {
        let home = temp("import");
        import_from_wsterm(&home).unwrap();
        assert!(!home.exists(), "nothing to import");
        let (old, new) = (home.join(".config/wsterm"), home.join(".config/cabostty/config.toml"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.toml"), "a").unwrap();
        import_from_wsterm(&home).unwrap();
        assert_eq!(fs::read_to_string(&new).unwrap(), "a");
        fs::write(&new, "b").unwrap();
        import_from_wsterm(&home).unwrap();
        assert_eq!(fs::read_to_string(&new).unwrap(), "b", "new settings must not be overwritten");
        fs::remove_dir_all(home).unwrap();
    }
}
