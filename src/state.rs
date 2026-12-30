//! Workspace の保存と復元。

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
    pub font_size: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWorkspace {
    pub name: Option<String>,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    pub cwd: Option<PathBuf>,
    pub agent_name: Option<String>,
}

impl State {
    pub fn capture(model: &Model, font_size: f32) -> Self {
        let workspaces = model.workspaces.iter().map(|ws| SavedWorkspace {
            name: ws.name.clone(),
            tabs: ws.tabs.iter().map(|t| SavedTab { cwd: t.cwd.clone(), agent_name: t.agent_name.clone() }).collect(),
            active: ws.active,
        });
        Self { workspaces: workspaces.collect(), active: model.active, font_size: Some(font_size) }
    }
}

/// 保存先。ロックを持つ 1 プロセスだけが読み書きする。
pub struct Store {
    dir: PathBuf,
    saved: Option<State>,
    _lock: File,
}

impl Store {
    pub fn default_dir() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/wsterm"))
    }

    /// 他の wsterm が使用中なら None。
    pub fn open(dir: &Path) -> io::Result<Option<Self>> {
        fs::create_dir_all(dir)?;
        let lock = File::create(dir.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { dir: dir.to_owned(), saved: None, _lock: lock })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    /// 壊れたファイルは、上書きで失わないよう state.json.broken に移す。
    pub fn load(&self) -> io::Result<State> {
        let bytes = match fs::read(self.path()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            other => other?,
        };
        serde_json::from_slice(&bytes).map_err(|e| {
            let _ = fs::rename(self.path(), self.dir.join("state.json.broken"));
            e.into()
        })
    }

    /// 前回から変わったときだけ書く。途中で落ちても壊れないよう、別名で書いてから置き換える。
    pub fn save(&mut self, state: State) -> io::Result<()> {
        if self.saved.as_ref() == Some(&state) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wsterm-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trip() {
        let mut m = Model::default();
        m.open_in_new_workspace(1, "a");
        m.open_in_active(2);
        m.open_in_new_workspace(3, "b");
        m.rename_workspace(m.workspaces[0].id, "ログイン修正");
        m.rename_agent(2, "レビュー担当");
        m.tab_mut(2).unwrap().cwd = Some("/tmp".into());
        m.select(0);
        let state = State::capture(&m, 15.0);
        assert_eq!(state.workspaces[0].tabs[1].cwd.as_deref(), Some(Path::new("/tmp")));

        let dir = temp("round-trip");
        let mut store = Store::open(&dir).unwrap().unwrap();
        assert_eq!(store.load().unwrap(), State::default());
        store.save(state.clone()).unwrap();
        assert!(Store::open(&dir).unwrap().is_none(), "2 つ目は使えない");
        drop(store);
        assert_eq!(Store::open(&dir).unwrap().unwrap().load().unwrap(), state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn broken_file_is_kept() {
        let dir = temp("broken");
        let store = Store::open(&dir).unwrap().unwrap();
        fs::write(dir.join("state.json"), "{oops").unwrap();
        assert!(store.load().is_err());
        assert_eq!(fs::read_to_string(dir.join("state.json.broken")).unwrap(), "{oops");
        assert_eq!(store.load().unwrap(), State::default());
        fs::remove_dir_all(dir).unwrap();
    }
}
