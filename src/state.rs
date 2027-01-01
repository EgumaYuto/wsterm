//! Saves and restores tabs.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::args::Args;
use crate::model::{Model, Pane, SectionId};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Called workspaces until 0.2.2. The key stays, so that existing files can be read.
    #[serde(rename = "workspaces")]
    pub tabs: Vec<SavedTab>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SavedSection>,
    pub active: usize,
    /// Offset from the configured font size (⌘+ / ⌘-).
    pub zoom: f32,
    /// The list of agents is collapsed. Until 0.3.0, `others_collapsed` hid only those outside cabostty.
    /// It is ignored, so that an update does not hide the others.
    pub agents_collapsed: bool,
    /// Directories chosen for new tabs, newest first.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "absolute_paths")]
    pub recent_dirs: Vec<PathBuf>,
}

/// Skips everything else instead of failing, because the tabs are worth more than this list.
fn absolute_paths<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<PathBuf>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let paths = value.as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(PathBuf::from);
    Ok(paths.filter(|path| path.is_absolute()).collect())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    pub name: Option<String>,
    /// Called tabs until 0.1.9, and the key stays. These are not the tabs of today.
    #[serde(rename = "tabs")]
    pub panes: Vec<SavedPane>,
    pub active: usize,
    /// Index in `State::sections`. None if the tab is outside any section.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSection {
    pub name: String,
    /// Index in `State::sections`.
    pub parent: Option<usize>,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPane {
    pub cwd: Option<PathBuf>,
    pub agent_name: Option<String>,
    /// Claude Code session to resume.
    pub session: Option<String>,
    /// How that Claude Code was started. Missing until 0.5.0, and if no arguments matter.
    #[serde(skip_serializing_if = "Args::is_empty")]
    pub args: Args,
    #[serde(default = "full_width")]
    pub width: f32,
}

impl SavedPane {
    fn capture(pane: &Pane) -> Self {
        let (session, args) = match (&pane.session, &pane.unresumed) {
            (Some(session), _) => (Some(session), pane.args.clone()),
            // So that the user also sees after another restart that it was not resumed.
            (None, Some(unresumed)) => (Some(&unresumed.session), Args::Other),
            (None, None) => (None, Args::default()),
        };
        Self {
            cwd: pane.cwd.clone(),
            agent_name: pane.agent_name.clone(),
            session: session.cloned(),
            args,
            width: pane.width,
        }
    }
}

fn full_width() -> f32 {
    1.0
}

impl State {
    pub fn capture(model: &Model, zoom: f32) -> Self {
        let index = |id: Option<SectionId>| model.sections.iter().position(|s| Some(s.id) == id);
        let sections = model.sections.iter().map(|s| SavedSection {
            name: s.name.clone(),
            parent: index(s.parent),
            collapsed: s.collapsed,
        });
        let tabs = model.tabs.iter().map(|tab| SavedTab {
            name: tab.name.clone(),
            panes: tab.panes.iter().map(SavedPane::capture).collect(),
            active: tab.active,
            section: index(tab.section),
        });
        Self {
            tabs: tabs.collect(),
            sections: sections.collect(),
            active: model.active,
            zoom,
            agents_collapsed: model.agents_collapsed,
            recent_dirs: model.recent_dirs.clone(),
        }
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
    /// The file could not be read and is still there. Never overwrite it, since it may hold the user's tabs.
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
        m.open_in_new_tab(1, "a", None);
        m.split_active(2);
        m.open_in_new_tab(3, "b", None);
        m.rename_tab(m.tabs[0].id, "ログイン修正");
        m.rename_agent(2, "レビュー担当");
        m.pane_mut(2).unwrap().cwd = Some("/tmp".into());
        m.pane_mut(2).unwrap().session = Some("s".into());
        m.select(0);
        m.agents_collapsed = true;
        m.remember_dir("/a".into());
        m.remember_dir("/b".into());
        let work = m.add_section(None, "work");
        m.add_section(Some(work), "empty");
        m.open_in_new_tab(4, "c", Some(work));
        m.toggle_section(work);
        m.focus(1);
        let state = State::capture(&m, 2.0);
        let section = |name: &str, parent, collapsed| SavedSection { name: name.into(), parent, collapsed };
        assert_eq!(state.sections, [section("work", None, true), section("empty", Some(0), false)]);
        assert_eq!((state.tabs[0].section, state.active), (Some(0), 1));
        assert!(state.agents_collapsed);
        assert_eq!(state.recent_dirs, [PathBuf::from("/b"), PathBuf::from("/a")]);
        assert_eq!(state.tabs[1].panes[1].cwd.as_deref(), Some(Path::new("/tmp")));
        assert_eq!(state.tabs[1].panes[1].session.as_deref(), Some("s"));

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
        assert_eq!(state.tabs[0].panes.iter().map(|p| p.width).collect::<Vec<_>>(), [1.0, 1.0]);
        assert!(!state.agents_collapsed);
    }

    #[test]
    fn reads_and_writes_state_from_before_tabs() {
        let json = r#"{"workspaces":[
            {"name":"fix","tabs":[
                {"cwd":"/a","agent_name":"helper","session":"s1","width":0.25},
                {"cwd":"/b","agent_name":null,"session":null,"width":0.75}],"active":1},
            {"name":null,"tabs":[{"cwd":null,"agent_name":null,"session":null,"width":1.0}],"active":0}],
            "active":1,"zoom":2.0,"agents_collapsed":true}"#;
        let pane = |cwd: Option<&str>, agent: Option<&str>, session: Option<&str>, width| SavedPane {
            cwd: cwd.map(PathBuf::from),
            agent_name: agent.map(str::to_owned),
            session: session.map(str::to_owned),
            args: Args::default(),
            width,
        };
        let split = vec![pane(Some("/a"), Some("helper"), Some("s1"), 0.25), pane(Some("/b"), None, None, 0.75)];
        let expected = State {
            tabs: vec![
                SavedTab { name: Some("fix".into()), panes: split, active: 1, section: None },
                SavedTab { name: None, panes: vec![pane(None, None, None, 1.0)], active: 0, section: None },
            ],
            sections: vec![],
            active: 1,
            zoom: 2.0,
            agents_collapsed: true,
            recent_dirs: vec![],
        };
        assert_eq!(serde_json::from_str::<State>(json).unwrap(), expected);
        let json: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_value(expected).unwrap(), json, "the format stays");
    }

    #[test]
    fn a_broken_list_of_directories_loses_no_tabs() {
        for (list, expected) in [
            ("null", &[][..]),
            ("3", &[]),
            (r#"{"a":"/a"}"#, &[]),
            (r#"["/a",null,4,["/b"],"","c","/d"]"#, &["/a", "/d"]),
        ] {
            let json = format!(r#"{{"workspaces":[{{"tabs":[{{"cwd":"/x"}}]}}],"recent_dirs":{list},"zoom":2.0}}"#);
            let state: State = serde_json::from_str(&json).unwrap();
            assert_eq!((state.tabs.len(), state.zoom), (1, 2.0), "{list}");
            assert_eq!(state.recent_dirs, expected.iter().map(PathBuf::from).collect::<Vec<_>>(), "{list}");
        }
    }

    #[test]
    fn ignores_whether_only_the_other_agents_were_collapsed() {
        let json = r#"{"workspaces":[{"name":"fix","tabs":[{"cwd":"/a"}]}],"zoom":2.0,"others_collapsed":true}"#;
        let state: State = serde_json::from_str(json).unwrap();
        assert!(!state.agents_collapsed);
        assert_eq!((state.tabs[0].name.as_deref(), state.zoom), (Some("fix"), 2.0));
        assert!(serde_json::to_value(state).unwrap().get("others_collapsed").is_none());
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
