//! A single shell (PTY and terminal emulator).

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;

use crate::model::TermId;

/// `_IOC(IOC_OUT, 't', 83, 128)` in <sys/ttycom.h>. The libc crate does not have it.
const TIOCPTYGNAME: libc::c_ulong = 0x4080_7453;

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
        let master = pty.file().try_clone()?;
        let config = Config { scrolling_history: 10_000, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let event_loop = EventLoop::new(term.clone(), proxy.clone(), pty, false, false)?;
        let sender = event_loop.channel();
        let _ = proxy.pty.set(sender.clone());
        event_loop.spawn();
        Ok(Self { term, size, tty: tty_of(&master), pty: sender, master })
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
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

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pty.send(Msg::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process;
    use std::time::{Duration, Instant};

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
        let size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
        let s = Session::spawn(1, None, Some(dir.clone()), size, tx, Arc::new(|| {})).unwrap();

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
}
