//! Inspects a terminal's foreground process (macOS).

use std::ffi::{CStr, c_void};
use std::fs;
use std::path::{Path, PathBuf};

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
    fn inspects_own_process() {
        let pid = std::process::id() as i32;
        assert!(argv(pid).unwrap()[0].contains("wsterm"));
        assert_eq!(cwd(pid).unwrap(), std::env::current_dir().unwrap());
    }
}
