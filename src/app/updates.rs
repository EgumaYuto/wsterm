//! Updating the app: follows the check and the download, and installs the new version on exit.

use std::time::{Duration, Instant};

use crate::i18n::t;
use crate::ui::title_bar::UpdateButton;
use crate::update::{Event, Update, Updater};

/// How long "Up to date" shows, and how long a click waits for the second one.
const SHOWN: Duration = Duration::from_secs(5);

enum UpdateState {
    Idle,
    Checking,
    UpToDate(Instant),
    Downloading(String),
    Ready(Update),
}

pub struct Updates {
    /// None if this instance cannot update the app.
    updater: Option<Updater>,
    state: UpdateState,
    /// The user asked for the check in progress, so report it if it fails.
    check_requested: bool,
    /// When the user asked to update while an agent was running. A second click updates.
    armed: Option<Instant>,
    relaunch: bool,
}

impl Updates {
    /// Never updates if `updater` is None.
    pub fn new(updater: Option<Updater>) -> Self {
        Self { updater, state: UpdateState::Idle, check_requested: false, armed: None, relaunch: false }
    }

    /// Follows what the updater did since the last call. Returns an error to show.
    pub fn handle_events(&mut self) -> Option<String> {
        let updater = self.updater.as_ref()?;
        let mut error = None;
        while let Ok(event) = updater.events.try_recv() {
            self.state = match event {
                Event::Checking => UpdateState::Checking,
                Event::UpToDate => UpdateState::UpToDate(Instant::now()),
                Event::Downloading(version) => UpdateState::Downloading(version),
                Event::Ready(update) => UpdateState::Ready(update),
                Event::CheckFailed(e) => {
                    // Being offline is normal, so report it only if the user asked.
                    if self.check_requested {
                        error = Some(t!("error.update_check", error = e));
                    }
                    UpdateState::Idle
                }
                Event::DownloadFailed(e) => {
                    error = Some(t!("error.update", error = e));
                    UpdateState::Idle
                }
            };
            self.check_requested &= matches!(self.state, UpdateState::Checking);
        }
        error
    }

    /// A new version is ready to install.
    pub fn ready(&self) -> bool {
        matches!(self.state, UpdateState::Ready(_))
    }

    fn armed(&self) -> bool {
        self.armed.is_some_and(|at| at.elapsed() < SHOWN)
    }

    /// What to show now. None if this instance cannot update the app.
    pub fn button(&self) -> Option<UpdateButton> {
        self.updater.as_ref()?;
        let (label, hint) = match &self.state {
            UpdateState::Checking => return Some(UpdateButton::Status(t!("update.checking").to_owned())),
            UpdateState::UpToDate(at) if at.elapsed() < SHOWN => {
                return Some(UpdateButton::Status(t!("update.up_to_date").to_owned()));
            }
            UpdateState::Downloading(version) => {
                return Some(UpdateButton::Status(t!("update.downloading", version = version)));
            }
            UpdateState::Ready(_) if self.armed() => (t!("update.confirm"), t!("update.confirm_hint").to_owned()),
            UpdateState::Ready(update) => (t!("update.button"), t!("update.install", version = update.version)),
            _ => (t!("update.button"), t!("update.check", version = env!("CARGO_PKG_VERSION"))),
        };
        Some(UpdateButton::Button { label, hint, dot: self.ready() })
    }

    /// Handles a click on the button: checks for an update, or returns true if the app should quit to install one.
    /// Asks for a second click while an agent is running.
    pub fn click(&mut self, agent_running: bool) -> bool {
        let Some(updater) = &self.updater else { return false };
        if !self.ready() {
            self.check_requested = true;
            updater.check();
        } else if agent_running && !self.armed() {
            self.armed = Some(Instant::now());
        } else {
            self.relaunch = true;
        }
        self.relaunch
    }

    /// Installs the new version if there is one, and opens it if the user asked for that.
    /// Call this last, once everything is saved.
    pub fn install_on_exit(&self) {
        let UpdateState::Ready(update) = &self.state else { return };
        if let Err(e) = update.install() {
            eprintln!("update failed: {e}");
        }
        if self.relaunch
            && let Err(e) = update.relaunch_after_exit()
        {
            eprintln!("relaunch failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::mpsc;

    fn start() -> (Updates, mpsc::Sender<Event>, mpsc::Receiver<()>) {
        let (updater, events, requests) = Updater::fake();
        (Updates::new(Some(updater)), events, requests)
    }

    fn ready() -> Event {
        Event::Ready(Update::fake("9.9.9", Path::new("/nonexistent/cabostty.app")))
    }

    fn status(updates: &Updates) -> String {
        match updates.button() {
            Some(UpdateButton::Status(text)) => text,
            _ => panic!("no status"),
        }
    }

    /// Label of the button, and whether it has a dot.
    fn label(updates: &Updates) -> (&'static str, bool) {
        match updates.button() {
            Some(UpdateButton::Button { label, dot, .. }) => (label, dot),
            _ => panic!("no button"),
        }
    }

    #[test]
    fn follows_the_events() {
        let (mut updates, events, _requests) = start();
        assert_eq!(label(&updates), (t!("update.button"), false));

        events.send(Event::Checking).unwrap();
        assert_eq!(updates.handle_events(), None);
        assert_eq!(status(&updates), t!("update.checking"));

        events.send(Event::UpToDate).unwrap();
        updates.handle_events();
        assert_eq!(status(&updates), t!("update.up_to_date"));
        updates.state = UpdateState::UpToDate(Instant::now() - SHOWN);
        assert_eq!(label(&updates), (t!("update.button"), false), "it shows only for a while");

        events.send(Event::Downloading("9.9.9".into())).unwrap();
        updates.handle_events();
        assert_eq!(status(&updates), t!("update.downloading", version = "9.9.9"));

        events.send(ready()).unwrap();
        assert_eq!(updates.handle_events(), None);
        assert!(updates.ready());
        assert_eq!(label(&updates), (t!("update.button"), true));
    }

    #[test]
    fn shows_nothing_without_an_updater() {
        let mut updates = Updates::new(None);
        assert!(updates.button().is_none());
        assert_eq!(updates.handle_events(), None);
        assert!(!updates.click(false));
    }

    #[test]
    fn a_failed_check_is_reported_only_if_the_user_asked() {
        let (mut updates, events, requests) = start();
        let fail = |updates: &mut Updates| {
            events.send(Event::Checking).unwrap();
            events.send(Event::CheckFailed("offline".into())).unwrap();
            updates.handle_events()
        };
        assert_eq!(fail(&mut updates), None);
        assert!(requests.try_recv().is_err());

        assert!(!updates.click(false), "checking does not quit");
        assert!(requests.try_recv().is_ok());
        assert_eq!(fail(&mut updates), Some(t!("error.update_check", error = "offline")));
        assert_eq!(label(&updates), (t!("update.button"), false));

        assert_eq!(fail(&mut updates), None, "the next check is automatic again");
    }

    #[test]
    fn a_failed_download_is_always_reported() {
        let (mut updates, events, _requests) = start();
        events.send(Event::Downloading("9.9.9".into())).unwrap();
        events.send(Event::DownloadFailed("disk full".into())).unwrap();
        assert_eq!(updates.handle_events(), Some(t!("error.update", error = "disk full")));
        assert_eq!(label(&updates), (t!("update.button"), false));
    }

    #[test]
    fn relaunching_takes_two_clicks_while_an_agent_runs() {
        let (mut updates, events, requests) = start();
        events.send(ready()).unwrap();
        updates.handle_events();
        assert!(!updates.click(true), "the first click only asks");
        assert_eq!(label(&updates), (t!("update.confirm"), true));

        // Later, it asks again.
        updates.armed = Some(Instant::now() - SHOWN);
        assert_eq!(label(&updates), (t!("update.button"), true));
        assert!(!updates.click(true), "the first click was too long ago");
        assert!(!updates.relaunch);
        assert!(updates.click(true));
        assert!(updates.relaunch);
        assert!(requests.try_recv().is_err(), "a click no longer checks");
    }

    #[test]
    fn relaunching_takes_one_click_without_an_agent() {
        let (mut updates, events, _requests) = start();
        events.send(ready()).unwrap();
        updates.handle_events();
        assert!(updates.click(false));
        assert!(updates.relaunch);
    }
}
