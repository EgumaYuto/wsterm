//! Inspects a terminal's foreground process (macOS).

use std::ffi::{CStr, c_void};
use std::fs;
use std::path::{Path, PathBuf};

use crate::args::{self, Args};
use crate::model::{Attached, OtherAgent, Place, Status};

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
    // The native version runs from ~/.local/share/claude/versions/<version>, and background sessions
    // put a title such as "claude bg-spare" in argv[0].
    if cmd.first().is_some_and(|e| e.contains("/claude/versions/"))
        || cmd.get(1).is_some_and(|a| a.starts_with("claude "))
    {
        return true;
    }
    // npm version: node /path/to/claude or node .../claude-code/cli.js
    cmd.first().is_some_and(|e| matches!(base(e), "node" | "bun"))
        && (is(2) || cmd.get(2).is_some_and(|a| a.contains("/claude-code/")))
}

/// How a Claude Code with this `argv`, as returned by `argv`, was started.
pub fn claude_args(argv: &[String], cwd: Option<&Path>) -> Args {
    // The program name, and the script if Node.js runs it.
    let skip = if argv.first().is_some_and(|e| matches!(base(e), "node" | "bun")) { 3 } else { 2 };
    Args::read(argv.get(skip..).unwrap_or_default(), cwd)
}

/// Where Claude Code keeps its files.
pub fn claude_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    dir.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude")))
}

/// What Claude Code tells about one of its processes in sessions/<pid>.json.
/// The format is not documented, so anything can be missing.
#[derive(Debug, Default)]
pub struct ClaudeSession {
    pub pid: i32,
    pub id: Option<String>,
    pub status: Option<Status>,
    /// Short ID of a background session, for `claude attach`.
    job: Option<String>,
    name: Option<String>,
    cwd: Option<PathBuf>,
    place: Option<Place>,
    /// A background session that no terminal shows.
    unwatched: bool,
    /// When the session started, in milliseconds since 1970.
    started: Option<u64>,
}

impl ClaudeSession {
    fn read(claude_dir: &Path, pid: i32) -> Option<Self> {
        let text = fs::read(claude_dir.join(format!("sessions/{pid}.json"))).ok()?;
        let info: serde_json::Value = serde_json::from_slice(&text).ok()?;
        let text = |key| info.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
        let job = text("jobId").map(str::to_owned);
        Some(Self {
            pid,
            id: text("sessionId").filter(|id| is_session_id(id)).map(str::to_owned),
            status: match text("status") {
                Some("busy") => Some(Status::Working),
                Some("waiting") => Some(Status::Waiting),
                Some("idle") => Some(Status::Idle),
                _ => None,
            },
            place: match text("kind") {
                Some("bg") => Some(Place::Background),
                Some("interactive") => Some(Place::Terminal),
                // Only background sessions have a job.
                _ => job.is_some().then_some(Place::Background),
            },
            job,
            name: text("name").map(str::to_owned),
            cwd: text("cwd").map(PathBuf::from),
            unwatched: info.get("unwatched").and_then(|v| v.as_bool()).unwrap_or_default(),
            started: info.get("startedAt").and_then(|v| v.as_u64()),
        })
    }

    /// Whether the process that wrote the file still runs. Its `pid` may belong to another one by now.
    fn is_running(&self) -> bool {
        // Tolerates small corrections of the clock.
        const MARGIN: u64 = 60_000;
        argv(self.pid).is_some_and(|argv| is_claude(&argv))
            && self.started.zip(info(self.pid)).is_none_or(|(at, process)| process.started <= at + MARGIN)
    }

    /// How to list the session if it is in none of our panes.
    pub fn describe(&self) -> OtherAgent {
        let cwd = self.cwd.clone().or_else(|| cwd(self.pid));
        let dir = || cwd.as_deref().map(auto_name);
        let place = self.place.unwrap_or(Place::Terminal);
        OtherAgent {
            label: self.name.clone().or_else(dir).unwrap_or_else(|| "Claude".into()),
            status: self.status,
            place,
            job: self.job.clone().filter(|job| place == Place::Background && is_job_id(job)),
            cwd,
        }
    }

    /// How to remember the session in the pane that shows it.
    pub fn attached(&self) -> Attached {
        Attached { job: self.job.clone(), name: self.name.clone() }
    }
}

/// Session that the Claude Code process `pid` has open now, and what it is doing.
pub fn session_in(claude_dir: &Path, pid: i32) -> Option<(String, Option<Status>)> {
    let session = ClaudeSession::read(claude_dir, pid)?;
    Some((session.id?, session.status))
}

/// All running sessions, oldest first.
pub fn sessions_in(claude_dir: &Path) -> Vec<ClaudeSession> {
    let files = fs::read_dir(claude_dir.join("sessions")).into_iter().flatten().flatten();
    let pids = files.filter_map(|file| file.file_name().to_str()?.strip_suffix(".json")?.parse().ok());
    let sessions = pids.filter_map(|pid| ClaudeSession::read(claude_dir, pid)).filter(ClaudeSession::is_running);
    let mut sessions: Vec<_> = sessions.collect();
    sessions.sort_by_key(|s| (s.started, s.pid));
    sessions
}

/// The background session that a Claude Code with these arguments and this terminal title shows, if any.
/// `claude attach` and `claude agents` show sessions of other processes and have no file of their own.
pub fn attached<'a>(sessions: &'a [ClaudeSession], argv: &[String], title: &str) -> Option<&'a ClaudeSession> {
    // The title can start with a symbol for the status.
    let title = match title.split_once(' ') {
        Some((symbol, rest)) if !symbol.contains(char::is_alphanumeric) => rest,
        _ => title,
    };
    // Skip the executable and the program name.
    let mut args = argv.iter().skip(2).map(String::as_str).skip_while(|&a| a != "attach" && a != "agents");
    let target = match args.next()? {
        "attach" => Some(args.find(|a| !a.starts_with('-'))?.trim()),
        _ => None,
    };
    let background = || sessions.iter().filter(|s| s.place == Some(Place::Background));
    let has_id = |s: &&ClaudeSession| target.is_some() && (s.job.as_deref() == target || s.id.as_deref() == target);
    if let Some(session) = background().find(has_id) {
        return Some(session);
    }
    // `claude attach` also takes a part of the name. The list of `claude agents` shows no session until
    // the user opens one, which puts its name in the title.
    let part = target.map(str::to_lowercase);
    let matches = |s: &&ClaudeSession| {
        s.name.as_deref().is_some_and(|name| match &part {
            Some(part) => name.to_lowercase().contains(part),
            None => name == title,
        })
    };
    background()
        .filter(matches)
        .min_by_key(|s| (s.unwatched, s.name.as_deref() != Some(title), s.name.as_deref() != target))
}

/// The ID goes into a shell command, so accept nothing but a UUID.
fn is_session_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// The ID goes into a shell command, so accept nothing but hexadecimal digits.
fn is_job_id(id: &str) -> bool {
    (1..=36).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Shell command that shows a background session.
pub fn attach_command(job: &str) -> Option<String> {
    is_job_id(job).then(|| format!("claude attach {job}"))
}

/// Shell command that reopens a session, with these arguments of `Args::Repeat`.
pub fn resume_command_in(claude_dir: &Path, id: &str, args: &[String]) -> Option<String> {
    if !is_session_id(id) {
        return None;
    }
    // A session without messages has no transcript, and resuming it would fail.
    let file = format!("{id}.jsonl");
    let mut projects = fs::read_dir(claude_dir.join("projects")).into_iter().flatten().flatten();
    let has_messages = projects.any(|dir| dir.path().join(&file).is_file());
    let command = if has_messages { format!("claude --resume {id}") } else { "claude".into() };
    Some(args.iter().fold(command, |command, arg| command + " " + &args::quote(arg)))
}

/// Facts about a process that do not change while it runs.
pub struct Info {
    /// Device number of its terminal.
    pub tty: u32,
    /// In milliseconds since 1970.
    started: u64,
}

pub fn info(pid: i32) -> Option<Info> {
    // SAFETY: the output buffer has the size of its type and is read only on success.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = size_of_val(&info) as i32;
        let ptr = (&raw mut info).cast::<c_void>();
        if libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, ptr, size) != size {
            return None;
        }
        Some(Info { tty: info.e_tdev, started: info.pbi_start_tvsec * 1000 })
    }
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

/// Automatic tab name: "repository (branch)" inside a Git repository.
pub fn auto_name(dir: &Path) -> String {
    if let Some(root) = dir.ancestors().find(|p| p.join(".git").exists()) {
        let repo = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return match branch(&root.join(".git")) {
            Some(b) if b != "main" && b != "master" => format!("{repo} ({b})"),
            _ => repo,
        };
    }
    dir_name(dir)
}

/// Name of a directory, whether or not it is in a repository. Reads no files.
pub fn dir_name(dir: &Path) -> String {
    if std::env::var_os("HOME").is_some_and(|h| Path::new(&h) == dir) {
        return "~".into();
    }
    dir.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned())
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
        let native = "/Users/me/.local/share/claude/versions/2.1.0";
        assert!(is_claude(&[native.into(), native.into(), "agents".into()]));
        assert!(is_claude(&["/opt/x/2.1.0".into(), "claude bg-spare".into(), "--bg-spare".into()]));
    }

    #[test]
    fn finds_the_arguments_of_claude() {
        let opus = Args::Repeat(vec!["--model=opus".into()]);
        for start in ["/opt/claude claude", "/opt/claude/versions/2.1.0 claude", "/usr/bin/node node /opt/claude"] {
            assert_eq!(claude_args(&cmd(&format!("{start} --model opus")), None), opus, "{start}");
            assert!(claude_args(&cmd(start), None).is_empty(), "{start}");
        }
        // After Node.js replaced them with the title of the process.
        assert!(claude_args(&cmd("/usr/bin/node claude "), None).is_empty());
        assert_eq!(claude_args(&cmd("/usr/bin/node claude  "), None), Args::Other);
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

        assert_eq!(resume_command_in(&dir, id, &[]).as_deref(), Some("claude"));
        fs::write(dir.join(format!("projects/-tmp/{id}.jsonl")), "{}").unwrap();
        assert_eq!(resume_command_in(&dir, id, &[]).unwrap(), format!("claude --resume {id}"));
        let args = ["--model=opus".into(), "--add-dir=/a b".into()];
        assert_eq!(
            resume_command_in(&dir, id, &args).unwrap(),
            format!("claude --resume {id} --model=opus '--add-dir=/a b'")
        );
        assert_eq!(resume_command_in(&dir, "$(date)", &[]), None);
        fs::remove_dir_all(dir).unwrap();
    }

    fn background(job: &str, name: &str, unwatched: bool) -> ClaudeSession {
        let (job, name) = (Some(job.to_owned()), Some(name.to_owned()));
        let id = Some("ed5aef47-9f7a-41b7-b774-429fb6d361e3".to_owned());
        ClaudeSession { id, job, name, unwatched, place: Some(Place::Background), ..Default::default() }
    }

    #[test]
    fn finds_the_attached_session() {
        let mut sessions = vec![
            background("aaaa1111", "Fix login", true),
            background("bbbb2222", "Fix login page", false),
            background("cccc3333", "Review", true),
        ];
        sessions[2].id = Some("cccc3333-9f7a-41b7-b774-429fb6d361e3".into());
        let job = |argv: &[&str], title: &str| {
            let argv: Vec<_> = argv.iter().map(|&a| a.to_owned()).collect();
            attached(&sessions, &argv, title).map(|s| s.job.clone().unwrap())
        };
        let attach = |target| job(&["/bin/claude", "claude", "attach", target], "");
        assert_eq!(attach("aaaa1111").as_deref(), Some("aaaa1111"));
        assert_eq!(attach("cccc3333-9f7a-41b7-b774-429fb6d361e3").as_deref(), Some("cccc3333"));
        assert_eq!(attach("rEv").as_deref(), Some("cccc3333"));
        assert_eq!(attach("fix").as_deref(), Some("bbbb2222"), "the one that a terminal shows");
        assert_eq!(attach("other"), None);
        assert_eq!(
            job(&["/usr/bin/node", "node", "/bin/claude", "attach", "cccc3333"], "").as_deref(),
            Some("cccc3333")
        );

        let agents = |title| job(&["/bin/claude", "claude", "agents"], title);
        assert_eq!(agents("Review").as_deref(), Some("cccc3333"));
        assert_eq!(agents("✳ Fix login").as_deref(), Some("aaaa1111"));
        assert_eq!(agents("3 awaiting input · claude agents"), None);
        assert_eq!(job(&["/bin/claude", "claude"], "Review"), None, "a session of its own");
        assert_eq!(job(&["/bin/claude", "claude", "attach"], "Review"), None);
    }

    #[test]
    fn reads_session_files_with_anything_missing() {
        let dir = std::env::temp_dir().join(format!("cabostty-describe-{}", std::process::id()));
        fs::create_dir_all(dir.join("sessions")).unwrap();
        let describe = |json: &str| {
            fs::write(dir.join("sessions/7.json"), json).unwrap();
            // A process that does not exist, so that its directory is unknown too.
            ClaudeSession::read(&dir, 7).map(|s| ClaudeSession { pid: -1, ..s }.describe())
        };
        let other = |label: &str, status, place| {
            let cwd = (label == "dir").then(|| "/nonexistent/dir".into());
            Some(OtherAgent { label: label.into(), status, place, job: None, cwd })
        };
        use Place::{Background, Terminal};
        assert_eq!(
            describe(r#"{"name":"a","kind":"bg","status":"waiting","new":[1]}"#),
            other("a", Some(Status::Waiting), Background)
        );
        assert_eq!(
            describe(r#"{"cwd":"/nonexistent/dir","kind":"interactive","status":"idle"}"#),
            other("dir", Some(Status::Idle), Terminal)
        );
        assert_eq!(describe(r#"{"name":" ","kind":"new","status":"new"}"#), other("Claude", None, Terminal));
        assert_eq!(describe(r#"{"name":1,"jobId":"x","status":{}}"#), other("Claude", None, Background));
        assert_eq!(describe("[]"), other("Claude", None, Terminal));
        assert_eq!(describe("{oops"), None);

        let job = |json: &str| describe(json).unwrap().job;
        assert_eq!(job(r#"{"kind":"bg","jobId":"5c128f21"}"#).as_deref(), Some("5c128f21"));
        assert_eq!(job(r#"{"kind":"bg","jobId":"$(date)"}"#), None);
        assert_eq!(job(r#"{"kind":"interactive","jobId":"5c128f21"}"#), None, "its terminal shows it");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn attaches_only_to_an_id_without_other_characters() {
        assert_eq!(attach_command("5c128f21").as_deref(), Some("claude attach 5c128f21"));
        for id in ["", "-", "--help", "5c12 8f21", "5c128f21;date", "5c128f21\n", "$(date)", "５", &"a".repeat(37)] {
            assert_eq!(attach_command(id), None, "{id:?}");
        }
    }

    #[test]
    fn lists_only_sessions_that_still_run() {
        let dir = std::env::temp_dir().join(format!("cabostty-running-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(sessions_in(&dir).is_empty(), "no directory");
        fs::create_dir_all(dir.join("sessions")).unwrap();
        // Symlink instead of copying: macOS kills copied system binaries.
        std::os::unix::fs::symlink("/bin/sleep", dir.join("claude")).unwrap();
        let mut run: Vec<_> = [dir.join("claude"), dir.join("claude"), dir.join("claude"), "/bin/sleep".into()]
            .iter()
            .map(|program| std::process::Command::new(program).arg("600").spawn().unwrap())
            .collect();
        let write = |pid: u32, json: &str| fs::write(dir.join(format!("sessions/{pid}.json")), json).unwrap();
        let pids: Vec<_> = run.iter().map(|child| child.id()).collect();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
        write(pids[0], &format!(r#"{{"startedAt":{}}}"#, now + 1));
        write(pids[1], &format!(r#"{{"startedAt":{now}}}"#));
        write(pids[2], r#"{"startedAt":1000}"#);
        write(pids[3], "{}");
        fs::write(dir.join("sessions/x.json"), "{}").unwrap();
        fs::write(dir.join("sessions/1.key"), "{}").unwrap();
        let listed = || sessions_in(&dir).iter().map(|s| s.pid as u32).collect::<Vec<_>>();
        assert_eq!(listed(), [pids[1], pids[0]], "neither older than its process nor of another program");
        write(pids[1], "{oops");
        assert_eq!(listed(), [pids[0]]);
        for child in &mut run {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(listed().is_empty(), "the processes ended");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inspects_own_process() {
        let pid = std::process::id() as i32;
        assert!(argv(pid).unwrap()[0].contains("cabostty"));
        assert_eq!(cwd(pid).unwrap(), std::env::current_dir().unwrap());
    }
}
