//! A single shell (PTY and terminal emulator).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, State};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;

use crate::model::TermId;

/// `_IOC(IOC_OUT, 't', 83, 128)` in <sys/ttycom.h>. The libc crate does not have it.
const TIOCPTYGNAME: libc::c_ulong = 0x4080_7453;

/// How long a command waits for the shell. After that it is typed anyway, and can show twice.
const SHELL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Proxy {
    id: TermId,
    events: mpsc::Sender<(TermId, Event)>,
    pty: Arc<OnceLock<EventLoopSender>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        match event {
            // Answer terminal queries without waiting for a repaint.
            Event::PtyWrite(text) => {
                if let Some(pty) = self.pty.get() {
                    let _ = pty.send(Msg::Input(text.into_bytes().into()));
                }
                return;
            }
            Event::Wakeup | Event::MouseCursorDirty | Event::CursorBlinkingChange => {}
            other => drop(self.events.send((self.id, other))),
        }
        (self.wake)();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
    pub cell_w: u16,
    pub cell_h: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl From<Size> for WindowSize {
    fn from(s: Size) -> Self {
        WindowSize { num_lines: s.rows as u16, num_cols: s.cols as u16, cell_width: s.cell_w, cell_height: s.cell_h }
    }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    pub size: Size,
    /// Device number of the terminal, as in `process::Info`. None if macOS does not tell.
    pub tty: Option<u32>,
    pty: EventLoopSender,
    master: File,
    /// Ends with the event loop, which owns the PTY and with it `pty_fd`.
    reader: Option<JoinHandle<(EventLoop<tty::Pty, Proxy>, State)>>,
    pty_fd: RawFd,
    /// The process started in the terminal, which leads a process group.
    pid: i32,
    /// Set while a command waits for the shell.
    held: RefCell<Option<Held>>,
}

/// Input to type once the shell is ready.
struct Held {
    /// The command, followed by what the user typed since.
    input: Vec<u8>,
    since: Instant,
}

/// Device number of the terminal that programs see on the other side of `master`.
fn tty_of(master: &File) -> Option<u32> {
    let mut name = [0u8; 128];
    // SAFETY: master is a valid fd, and TIOCPTYGNAME writes at most 128 bytes.
    if unsafe { libc::ioctl(master.as_raw_fd(), TIOCPTYGNAME, name.as_mut_ptr()) } != 0 {
        return None;
    }
    let path = CStr::from_bytes_until_nul(&name).ok()?.to_str().ok()?;
    Some(std::fs::metadata(path).ok()?.rdev() as u32)
}

impl Session {
    /// Runs the login shell of the user if `shell` is None.
    pub fn spawn(
        id: TermId,
        shell: Option<&Path>,
        cwd: Option<PathBuf>,
        size: Size,
        events: mpsc::Sender<(TermId, Event)>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Self> {
        let proxy = Proxy { id, events, pty: Arc::default(), wake };
        let options = tty::Options {
            shell: shell.map(|path| tty::Shell::new(path.to_string_lossy().into_owned(), vec![])),
            working_directory: cwd,
            env: HashMap::from([
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
                ("TERM_PROGRAM".into(), "cabostty".into()),
            ]),
            ..Default::default()
        };
        let pty = tty::new(&options, size.into(), id)?;
        let (pty_fd, pid) = (pty.file().as_raw_fd(), pty.child().id() as i32);
        let master = pty.file().try_clone()?;
        let config = Config { scrolling_history: 10_000, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let event_loop = EventLoop::new(term.clone(), proxy.clone(), pty, false, false)?;
        let sender = event_loop.channel();
        let _ = proxy.pty.set(sender.clone());
        let reader = Some(event_loop.spawn());
        Ok(Self {
            term,
            size,
            tty: tty_of(&master),
            pty: sender,
            master,
            reader,
            pty_fd,
            pid,
            held: RefCell::default(),
        })
    }

    /// Types a command into a shell that is still starting, once it is ready. `type_held` does that.
    pub fn run(&self, command: &str) {
        let input = format!("{command}\r").into_bytes();
        *self.held.borrow_mut() = Some(Held { input, since: Instant::now() });
    }

    /// Types the waiting command and what the user typed after it, if the shell is ready or takes too long.
    /// Returns whether it still waits.
    pub fn type_held(&self) -> bool {
        let mut held = self.held.borrow_mut();
        if held.as_ref().is_some_and(|h| !self.reads_keys() && h.since.elapsed() < SHELL_TIMEOUT) {
            return true;
        }
        if let Some(held) = held.take() {
            self.reply(held.input);
        }
        false
    }

    /// Whether a program reads single keys and shows them itself, as shells do at their prompt.
    /// Before that, the terminal shows all input at once, and the shell shows it again at the prompt.
    fn reads_keys(&self) -> bool {
        // SAFETY: master is a valid fd owned by self, termios is plain data and is read only on success.
        unsafe {
            let mut termios: libc::termios = std::mem::zeroed();
            libc::tcgetattr(self.master.as_raw_fd(), &mut termios) == 0
                && termios.c_lflag & (libc::ICANON | libc::ECHO) == 0
        }
    }

    /// Sends input of the user. It waits behind a command that waits.
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        match &mut *self.held.borrow_mut() {
            Some(held) => held.input.extend_from_slice(&bytes),
            None => self.reply(bytes),
        }
    }

    /// Sends the answer to a query of a program, which may need it before the shell gets ready.
    pub fn reply(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.pty.send(Msg::Input(bytes));
        }
    }

    pub fn resize(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            let _ = self.pty.send(Msg::Resize(size.into()));
            self.term.lock().resize(size);
        }
    }

    /// Leader of the foreground process group.
    pub fn foreground_pid(&self) -> Option<i32> {
        // SAFETY: master is a valid fd owned by self.
        let pid = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        (pid > 0).then_some(pid)
    }
}

/// Whether a child process ended, or was already waited for. Leaves it to be waited for.
fn has_ended(pid: i32) -> bool {
    // SAFETY: siginfo_t is plain data, and waitid writes only to it.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, options) != 0 || info.si_pid == pid
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pty.send(Msg::Shutdown);
        let (Some(reader), fd, pid) = (self.reader.take(), self.pty_fd, self.pid) else { return };
        // Dropping the PTY waits for its process, and only then closes the terminal. That can take forever:
        // a process that exits first waits for its output to be read, which nobody does any more.
        // So close the terminal before.
        std::thread::spawn(move || {
            let Ok((event_loop, _)) = reader.join() else { return };
            if let Ok(null) = File::open("/dev/null") {
                // SAFETY: event_loop still owns fd, which stays valid but no longer refers to the terminal.
                unsafe { libc::dup2(null.as_raw_fd(), fd) };
            }
            // `login` outlives a hangup while it starts the shell, and a shell that opens the closed terminal
            // hangs until it gets a signal. So repeat the hangup, but not forever: a program may ignore it.
            for _ in 0..20 {
                if has_ended(pid) {
                    break;
                }
                // SAFETY: the process was not waited for yet, so no other group can have this ID.
                unsafe { libc::kill(-pid, libc::SIGHUP) };
                std::thread::sleep(Duration::from_millis(250));
            }
            drop(event_loop);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process;
    use std::os::unix::fs::PermissionsExt;

    fn wait(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timeout: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Runs a real shell and checks output, cwd, and detection of claude starting and stopping.
    #[test]
    fn shell_round_trip_and_agent_detection() {
        let dir = std::env::temp_dir().join(format!("cabostty-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        // Symlink instead of copying: macOS kills copied system binaries.
        std::os::unix::fs::symlink("/bin/sleep", dir.join("claude")).unwrap();

        let (tx, _rx) = mpsc::channel();
        let s = Session::spawn(1, None, Some(dir.clone()), SIZE, tx, Arc::new(|| {})).unwrap();

        let claude = || s.foreground_pid().and_then(process::argv).is_some_and(|a| process::is_claude(&a));
        let screen = || {
            let t = s.term.lock();
            t.renderable_content().display_iter.map(|c| c.c).collect::<String>()
        };

        s.write(&b"echo out-$((40+2))-\xe6\x97\xa5\r"[..]);
        wait("echo output", || screen().contains("out-42-日"));
        wait("cwd", || s.foreground_pid().and_then(process::cwd).as_deref() == Some(&*dir));
        assert!(!claude());
        s.write(&b"./claude 60\r"[..]);
        wait("claude started", claude);
        s.write(&b"\x03"[..]);
        wait("claude stopped", || !claude());

        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    const SIZE: Size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };

    /// Runs like the default shell, but without the configuration of the user.
    const LOGIN: &str = "exec /usr/bin/login -flpq \"$USER\" /bin/zsh -f";

    /// A temporary directory with programs to run instead of the default shell.
    struct Dir(PathBuf);

    impl Dir {
        /// `test` must be unique, because tests run at the same time.
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("cabostty-{test}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn script(&self, name: &str, script: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        fn open(&self, shell: &Path) -> Session {
            let (tx, _) = mpsc::channel();
            Session::spawn(1, Some(shell), Some(self.0.clone()), SIZE, tx, Arc::new(|| {})).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What the terminal shows, without spaces at the end of the lines.
    fn screen(s: &Session) -> String {
        let term = s.term.lock();
        let cells: Vec<char> = term.renderable_content().display_iter.map(|cell| cell.c).collect();
        let lines = cells.chunks(SIZE.cols).map(|line| line.iter().collect::<String>().trim_end().to_owned());
        lines.collect::<Vec<_>>().join("\n")
    }

    /// Runs a command while the shell starts and types another one meanwhile. Returns what the terminal shows.
    fn run_at_start(dir: &Dir, shell: &str) -> String {
        let s = dir.open(&dir.script("shell", shell));
        s.run("echo command-$((40+2))");
        s.write(&b"echo ty"[..]);
        s.write(&b"ped-$((40+3))\r"[..]);
        wait("both commands ran", || {
            s.type_held();
            screen(&s).contains("\ntyped-43")
        });
        screen(&s)
    }

    /// The shells that come with macOS, with a configuration that takes `delay` seconds.
    fn shells(dir: &Dir, delay: &str) -> [String; 2] {
        let home = dir.0.display();
        for file in [".zshrc", ".bashrc"] {
            std::fs::write(dir.0.join(file), format!("sleep {delay}\nPS1='> '\n")).unwrap();
        }
        [
            format!("HOME='{home}' ZDOTDIR='{home}' exec /bin/zsh -d"),
            format!("HOME='{home}' exec /bin/bash --rcfile '{home}/.bashrc'"),
        ]
    }

    #[test]
    fn a_command_shows_once_and_before_what_is_typed_meanwhile() {
        let dir = Dir::new("once");
        for delay in ["0", "1.5"] {
            for shell in shells(&dir, delay) {
                let screen = run_at_start(&dir, &shell);
                let end = screen.trim_end();
                assert_eq!(end.matches("echo command").count(), 1, "{shell}, {delay} s:\n{end}");
                let at = |text| end.find(text).unwrap_or_else(|| panic!("no {text} with {shell}:\n{end}"));
                assert!(at("> echo command-$((40+2))\ncommand-42\n") < at("echo typed-$((40+3))"), "{end}");
            }
        }
    }

    /// Such as a shell without a line editor.
    #[test]
    fn a_command_runs_even_if_the_shell_never_gets_ready() {
        let dir = Dir::new("never");
        let start = Instant::now();
        let screen = run_at_start(&dir, "while read -r line; do eval \"$line\"; done");
        assert!(start.elapsed() >= SHELL_TIMEOUT);
        assert!(screen.contains("\ncommand-42\n"), "{screen}");
    }

    /// A program may wait for the answer before the shell gets ready.
    #[test]
    fn answers_to_programs_do_not_wait() {
        let dir = Dir::new("answer");
        let s = dir.open(&dir.script("shell", "read -r answer; echo \"got $answer\"; exec /bin/zsh -f"));
        s.run("echo command-$((40+2))");
        s.reply(&b"answer\r"[..]);
        wait("the answer", || screen(&s).contains("got answer"));
        assert!(s.held.borrow().is_some());
        wait("the command", || !s.type_held() && screen(&s).contains("\ncommand-42"));
    }

    /// Whether a process is left in a process group.
    fn is_left(group: i32) -> bool {
        // SAFETY: signal 0 only checks that the group has a process.
        unsafe { libc::kill(-group, 0) == 0 }
    }

    /// Closes sessions while `login` and the shell are still starting.
    #[test]
    fn no_process_is_left_after_closing_quickly() {
        let dir = Dir::new("close");
        let shells = [dir.script("login", LOGIN), dir.script("shell", "exec /bin/zsh -f")];
        let mut groups = vec![];
        for ms in [5, 10, 15, 20, 30, 50] {
            for shell in shells.iter().cycle().take(8) {
                let s = dir.open(shell);
                std::thread::sleep(Duration::from_millis(ms));
                groups.push(s.pid);
                let start = Instant::now();
                drop(s);
                assert!(start.elapsed() < Duration::from_secs(1), "closing blocks");
            }
        }
        wait("the processes ended", || !groups.iter().any(|&group| is_left(group)));
    }

    /// The output that nobody reads any more must not keep the shell from exiting.
    #[test]
    fn no_process_is_left_after_closing_during_output() {
        let dir = Dir::new("output");
        let s = dir.open(&dir.script("login", LOGIN));
        s.write(&b"/usr/bin/yes & touch ready\r"[..]);
        wait("the output started", || dir.0.join("ready").exists());
        std::thread::sleep(Duration::from_millis(200));
        let groups = [s.pid, s.foreground_pid().unwrap()];
        assert_ne!(groups[0], groups[1], "the shell has its own group");
        drop(s);
        wait("the processes ended", || !groups.iter().any(|&group| is_left(group)));
    }

    #[test]
    fn closing_sends_a_hangup() {
        let dir = Dir::new("hangup");
        let script = "trap 'touch hangup; exit' HUP\ntouch ready\nwhile :; do sleep 0.1; done";
        let s = dir.open(&dir.script("shell", script));
        wait("the program started", || dir.0.join("ready").exists());
        drop(s);
        wait("the hangup", || dir.0.join("hangup").exists());
    }
}
