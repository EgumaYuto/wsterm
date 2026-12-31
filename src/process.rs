//! Inspects a terminal's foreground process (macOS).

use std::ffi::{CStr, c_void};
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::Status;

/// Returns the executable path followed by argv.
pub fn argv(pid: i32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = 0usize;
    let null = std::ptr::null_mut();
    // SAFETY: the first call gets the size, and the second writes into a buffer of that size.
    let buf = unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, null, &mut size, null, 0) != 0 {
            return None;
        }
        let mut buf = vec![0u8; size];
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast::<c_void>(), &mut size, null, 0) != 0 {
            return None;
        }
        buf.truncate(size);
        buf
    };
    parse_procargs(&buf)
}

/// Layout: argc (i32) | exec path | NUL padding | argv[0] NUL argv[1] NUL ...
fn parse_procargs(buf: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    let rest = &buf[4..];
    let exec_end = rest.iter().position(|&b| b == 0)?;
    let exec = String::from_utf8_lossy(&rest[..exec_end]).into_owned();
    let args_at = exec_end + rest[exec_end..].iter().position(|&b| b != 0)?;
    let args = rest[args_at..].split(|&b| b == 0).take(argc);
    Some(std::iter::once(exec).chain(args.map(|a| String::from_utf8_lossy(a).into_owned())).collect())
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `cmd[0]` is the executable path and `cmd[1..]` is argv.
pub fn is_claude(cmd: &[String]) -> bool {
    let is = |i: usize| cmd.get(i).is_some_and(|a| base(a) == "claude");
    if is(0) || is(1) {
        return true;
    }
    // npm version: node /path/to/claude or node .../claude-code/cli.js
    cmd.first().is_some_and(|e| matches!(base(e), "node" | "bun"))
        && (is(2) || cmd.get(2).is_some_and(|a| a.contains("/claude-code/")))
}

fn claude_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    dir.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude")))
}

/// Session that the Claude Code process `pid` has open now, and what it is doing.
pub fn claude_session(pid: i32) -> Option<(String, Option<Status>)> {
    session_in(&claude_dir()?, pid)
}

/// Claude Code describes each running process in sessions/<pid>.json.
fn session_in(claude_dir: &Path, pid: i32) -> Option<(String, Option<Status>)> {
    let text = fs::read(claude_dir.join(format!("sessions/{pid}.json"))).ok()?;
    let info: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let id = info.get("sessionId")?.as_str()?;
    let status = match info.get("status").and_then(|s| s.as_str()) {
        Some("busy") => Some(Status::Working),
        Some("waiting") => Some(Status::Waiting),
        Some("idle") => Some(Status::Idle),
        _ => None,
    };
    is_session_id(id).then(|| (id.to_owned(), status))
}

/// The ID goes into a shell command, so accept nothing but a UUID.
fn is_session_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Shell command that reopens a session.
pub fn resume_command(id: &str) -> Option<String> {
    resume_command_in(&claude_dir()?, id)
}

fn resume_command_in(claude_dir: &Path, id: &str) -> Option<String> {
    if !is_session_id(id) {
        return None;
    }
    // A session without messages has no transcript, and resuming it would fail.
    let file = format!("{id}.jsonl");
    let mut projects = fs::read_dir(claude_dir.join("projects")).into_iter().flatten().flatten();
    let has_messages = projects.any(|dir| dir.path().join(&file).is_file());
    Some(if has_messages { format!("claude --resume {id}") } else { "claude".into() })
}

pub fn cwd(pid: i32) -> Option<PathBuf> {
    // SAFETY: the output buffer has the size of its type and is read only on success.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
        let size = size_of_val(&info) as i32;
        let ptr = (&raw mut info).cast::<c_void>();
        if libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, ptr, size) != size {
            return None;
        }
        let path = CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast());
        Some(PathBuf::from(path.to_string_lossy().into_owned()))
    }
}

/// Automatic workspace name: "repository (branch)" inside a Git repository.
pub fn auto_name(dir: &Path) -> String {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    if let Some(root) = dir.ancestors().find(|p| p.join(".git").exists()) {
        let repo = name(root).unwrap_or_default();
        return match branch(&root.join(".git")) {
            Some(b) if b != "main" && b != "master" => format!("{repo} ({b})"),
            _ => repo,
        };
    }
    if std::env::var_os("HOME").is_some_and(|h| Path::new(&h) == dir) {
        return "~".into();
    }
    name(dir).unwrap_or_else(|| "/".into())
}

fn branch(dot_git: &Path) -> Option<String> {
    let git_dir = if dot_git.is_file() {
        // worktree / submodule: "gitdir: <path>"
        let text = fs::read_to_string(dot_git).ok()?;
        dot_git.parent()?.join(text.strip_prefix("gitdir:")?.trim())
    } else {
        dot_git.to_owned()
    };
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim().strip_prefix("ref: refs/heads/").map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn recognizes_claude() {
        assert!(is_claude(&cmd("/opt/x/versions/2.1.0 claude --resume")));
        assert!(is_claude(&cmd("/usr/local/bin/claude /usr/local/bin/claude")));
        assert!(is_claude(&cmd("/usr/bin/node node /usr/local/bin/claude")));
        assert!(!is_claude(&cmd("/usr/bin/vim vim claude")));
        assert!(!is_claude(&cmd("/bin/zsh -zsh")));
    }

    #[test]
    fn finds_and_resumes_sessions() {
        let dir = std::env::temp_dir().join(format!("cabostty-claude-{}", std::process::id()));
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::create_dir_all(dir.join("projects/-tmp")).unwrap();
        let id = "ed5aef47-9f7a-41b7-b774-429fb6d361e3";
        fs::write(dir.join("sessions/7.json"), format!(r#"{{"pid":7,"sessionId":"{id}","status":"busy"}}"#)).unwrap();
        fs::write(dir.join("sessions/8.json"), r#"{"sessionId":"x; rm -r important-directory-000000"}"#).unwrap();
        assert_eq!(session_in(&dir, 7), Some((id.to_owned(), Some(Status::Working))));
        assert_eq!(session_in(&dir, 8), None);
        assert_eq!(session_in(&dir, 9), None);

        assert_eq!(resume_command_in(&dir, id).as_deref(), Some("claude"));
        fs::write(dir.join(format!("projects/-tmp/{id}.jsonl")), "{}").unwrap();
        assert_eq!(resume_command_in(&dir, id).unwrap(), format!("claude --resume {id}"));
        assert_eq!(resume_command_in(&dir, "$(date)"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inspects_own_process() {
        let pid = std::process::id() as i32;
        assert!(argv(pid).unwrap()[0].contains("cabostty"));
        assert_eq!(cwd(pid).unwrap(), std::env::current_dir().unwrap());
    }
}
