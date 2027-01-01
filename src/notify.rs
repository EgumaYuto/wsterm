//! Notifications of macOS about agents that start to need an answer: when to show them, and showing them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, UNIX_EPOCH};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use crate::i18n::t;
use crate::model::{Model, Pane, Status, TermId};

/// An agent counts as gone once its status was missing in this many checks in a row, because it can be missing
/// for a moment. At the start, those already waiting can take as many checks to appear.
const CHECKS: u8 = 3;

/// How long quitting waits until macOS has removed the notifications.
const REMOVAL: Duration = Duration::from_millis(500);

/// An agent that cabostty can show.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Agent {
    Pane(TermId),
    /// A background session, by its ID. The same whether or not one of our panes shows it.
    Job(String),
}

impl Agent {
    fn of(pane: &Pane) -> Self {
        let job = pane.attached.as_ref().and_then(|attached| attached.job.clone());
        job.map_or(Self::Pane(pane.id), Self::Job)
    }

    /// Identifies the notification to macOS, which can keep it longer than cabostty runs. `run` tells the runs apart.
    fn id(&self, run: &str) -> String {
        match self {
            Self::Pane(id) => format!("{run}/pane/{id}"),
            Self::Job(job) => format!("{run}/job/{job}"),
        }
    }

    /// None if another run of cabostty showed the notification.
    fn from_id(id: &str, run: &str) -> Option<Self> {
        match id.strip_prefix(run)?.strip_prefix('/')?.split_once('/')? {
            ("pane", id) => id.parse().ok().map(Self::Pane),
            ("job", job) => Some(Self::Job(job.to_owned())),
            _ => None,
        }
    }
}

/// What is known about an agent.
struct Seen {
    waiting: bool,
    /// A notification tells that it is waiting.
    shown: bool,
    /// How many checks in a row did not tell its status.
    missing: u8,
}

/// Decides when to notify.
pub struct Notifications {
    /// None if there is no way to show any.
    center: Option<Center>,
    agents: HashMap<Agent, Seen>,
    /// Checks since the start, up to `CHECKS`.
    checks: u8,
    /// The user does not allow notifications from cabostty, as far as we know.
    denied: bool,
}

impl Notifications {
    /// Never notifies if `center` is None.
    pub fn new(center: Option<Center>) -> Self {
        Self { center, agents: HashMap::new(), checks: 0, denied: false }
    }

    /// Call this after each check of the agents. `background` includes the background sessions that no pane shows.
    /// `front` tells whether cabostty is the front app.
    pub fn update(&mut self, model: &Model, background: bool, front: bool, enabled: bool) {
        let watched = model.active_pane().filter(|_| front).map(Agent::of);
        let ours = model.agents().map(|(tab, pane)| (Agent::of(pane), tab.agent_name(pane), pane.status));
        let others = model.others.iter().filter(|_| background);
        // Without an ID, cabostty cannot open it.
        let others = others.filter_map(|a| Some((Agent::Job(a.job.clone()?), a.label.as_str(), a.status)));

        for seen in self.agents.values_mut() {
            seen.missing += 1;
        }
        for (agent, name, status) in ours.chain(others) {
            let Some(status) = status else { continue };
            let waiting = status == Status::Waiting;
            let new = Seen { waiting: waiting && self.checks < CHECKS, shown: false, missing: 0 };
            let seen = self.agents.entry(agent.clone()).or_insert(new);
            seen.missing = 0;
            let started = waiting && !seen.waiting;
            seen.waiting = waiting;
            if started && enabled && watched.as_ref() != Some(&agent) {
                seen.shown = true;
                let name = name.to_owned();
                send(&self.center, Request::Show { agent, name });
            }
        }
        self.agents.retain(|agent, seen| {
            let gone = seen.missing >= CHECKS;
            if seen.shown && (gone || !seen.waiting || !enabled) {
                seen.shown = false;
                send(&self.center, Request::Remove(agent.clone()));
            }
            !gone
        });
        self.checks = CHECKS.min(self.checks + 1);
    }

    /// Agents whose notifications the user clicked since the last call. They can be gone by now.
    pub fn clicked(&mut self) -> Vec<Agent> {
        let mut clicked = Vec::new();
        for event in self.center.iter().flat_map(|center| center.events.try_iter()) {
            match event {
                Event::Clicked(agent) => clicked.push(agent),
                Event::Denied(denied) => self.denied = denied,
            }
        }
        clicked
    }

    /// Asks macOS whether the user allows notifications, without asking the user. `denied` tells later.
    pub fn check_permission(&self) {
        send(&self.center, Request::CheckPermission);
    }

    pub fn denied(&self) -> bool {
        self.denied
    }

    /// Removes all notifications, because a click on them would do nothing any more.
    pub fn remove_on_exit(&mut self) {
        let shown: Vec<_> = self.agents.drain().filter(|(_, seen)| seen.shown).collect();
        if shown.is_empty() {
            return;
        }
        for (agent, _) in shown {
            send(&self.center, Request::Remove(agent));
        }
        send(&self.center, Request::Finish);
    }
}

fn send(center: &Option<Center>, request: Request) {
    if let Some(center) = center {
        (center.send)(request);
    }
}

#[derive(Debug, PartialEq)]
pub enum Request {
    /// Asks the user for permission first, unless they have answered before.
    Show {
        agent: Agent,
        name: String,
    },
    Remove(Agent),
    CheckPermission,
    /// Waits until the requests before this one are done.
    Finish,
}

#[derive(Debug)]
pub enum Event {
    Clicked(Agent),
    /// Whether the user has refused the permission.
    Denied(bool),
}

/// Shows the notifications. Everything that fails here only means that there is none.
pub struct Center {
    send: Box<dyn Fn(Request)>,
    events: mpsc::Receiver<Event>,
}

impl Center {
    /// Returns None when not running from an app bundle, such as with `cargo run`.
    /// `wake` is called after each event, in any thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        // Without a bundle, asking for the center ends the program.
        NSBundle::mainBundle().bundleIdentifier()?;
        let (tx, events) = mpsc::channel();
        let notify: Notify = Arc::new(move |event| {
            let _ = tx.send(event);
            wake();
        });
        let run = UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos().to_string();
        let delegate = Delegate::new(Ivars { run: run.clone(), notify: notify.clone() });
        // The center does not keep the delegate alive, but the closure below does.
        center().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let queue = Arc::new(Mutex::new(Queue::default()));
        let send = move |request| {
            let _ = &delegate;
            match request {
                Request::Show { agent, name } => show(&queue, &notify, Notice { id: agent.id(&run), name }),
                Request::Remove(agent) => remove(&queue, &agent.id(&run)),
                Request::CheckPermission => check_permission(&notify),
                Request::Finish => finish(),
            }
        };
        Some(Self { send: Box::new(send), events })
    }

    /// Shows nothing. Returns the requests instead, and a way to send events.
    #[cfg(test)]
    pub fn fake() -> (Self, mpsc::Receiver<Request>, mpsc::Sender<Event>) {
        let (tx, requests) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        let send = Box::new(move |request| drop(tx.send(request)));
        (Self { send, events }, requests, events_tx)
    }
}

type Notify = Arc<dyn Fn(Event) + Send + Sync>;

struct Notice {
    id: String,
    name: String,
}

/// What waits for the answer of the user to the question for permission.
#[derive(Default)]
struct Queue {
    asking: bool,
    notices: Vec<Notice>,
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

/// Shows the notice once the user allows it. macOS asks only the first time.
fn show(queue: &Arc<Mutex<Queue>>, notify: &Notify, notice: Notice) {
    {
        let mut queue = queue.lock().unwrap();
        queue.notices.push(notice);
        if std::mem::replace(&mut queue.asking, true) {
            return;
        }
    }
    let (queue, notify) = (queue.clone(), notify.clone());
    let answered = RcBlock::new(move |granted: Bool, _error| {
        // Keep the lock while adding, so that `remove` comes either before or after it.
        let mut queue = queue.lock().unwrap();
        queue.asking = false;
        for notice in std::mem::take(&mut queue.notices) {
            if granted.as_bool() {
                add(&notice);
            }
        }
        drop(queue);
        check_permission(&notify);
    });
    center().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &answered);
}

fn add(notice: &Notice) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&notice.name));
    content.setBody(&NSString::from_str(t!("agent.needs_answer")));
    let id = NSString::from_str(&notice.id);
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    center().addNotificationRequest_withCompletionHandler(&request, None);
}

fn remove(queue: &Mutex<Queue>, id: &str) {
    let mut queue = queue.lock().unwrap();
    queue.notices.retain(|notice| notice.id != id);
    let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
    center().removePendingNotificationRequestsWithIdentifiers(&ids);
    center().removeDeliveredNotificationsWithIdentifiers(&ids);
}

fn check_permission(notify: &Notify) {
    let notify = notify.clone();
    let got = RcBlock::new(move |settings: std::ptr::NonNull<_>| {
        // SAFETY: macOS passes valid settings.
        let settings: &objc2_user_notifications::UNNotificationSettings = unsafe { settings.as_ref() };
        notify(Event::Denied(settings.authorizationStatus() == UNAuthorizationStatus::Denied));
    });
    center().getNotificationSettingsWithCompletionHandler(&got);
}

/// macOS handles the requests in order, so the answer to this one means that the others are done.
fn finish() {
    let (tx, rx) = mpsc::channel();
    let got = RcBlock::new(move |_| {
        let _ = tx.send(());
    });
    center().getDeliveredNotificationsWithCompletionHandler(&got);
    let _ = rx.recv_timeout(REMOVAL);
}

struct Ivars {
    run: String,
    notify: Notify,
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and `Delegate` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the signatures of the protocol. Both can run in any thread, as `Ivars` is `Sync`.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Without this, macOS shows nothing while cabostty is the front app.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            if let Some(agent) = Agent::from_id(&id, &self.ivars().run) {
                (self.ivars().notify)(Event::Clicked(agent));
            }
            done.call(());
        }
    }
);

impl Delegate {
    fn new(ivars: Ivars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        // SAFETY: this is the initializer of NSObject.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{OtherAgent, Place};

    /// Agents in two tabs, named "1" and "2", without showing anything.
    struct Test {
        model: Model,
        notifications: Notifications,
        requests: mpsc::Receiver<Request>,
        enabled: bool,
    }

    impl Test {
        /// The checks at the start are over.
        fn new() -> Self {
            let mut test = Self::starting();
            (0..CHECKS).for_each(|_| drop(test.check()));
            test
        }

        fn starting() -> Self {
            let mut model = Model::default();
            for id in [1, 2] {
                model.open_in_new_tab(id, &id.to_string(), None);
                let pane = model.pane_mut(id).unwrap();
                (pane.agent, pane.status) = (true, Some(Status::Working));
            }
            let (center, requests, _) = Center::fake();
            Self { model, notifications: Notifications::new(Some(center)), requests, enabled: true }
        }

        fn set(&mut self, id: TermId, status: Option<Status>) {
            self.model.pane_mut(id).unwrap().status = status;
        }

        /// Returns what one check requests, while another app is in the front.
        fn check(&mut self) -> Vec<Request> {
            self.notifications.update(&self.model, true, false, self.enabled);
            self.requests.try_iter().collect()
        }
    }

    fn show(id: TermId) -> Request {
        Request::Show { agent: Agent::Pane(id), name: id.to_string() }
    }

    fn remove(id: TermId) -> Request {
        Request::Remove(Agent::Pane(id))
    }

    #[test]
    fn notifies_once_each_time_an_agent_starts_to_wait() {
        let mut test = Test::new();
        for _ in 0..2 {
            test.set(1, Some(Status::Waiting));
            assert_eq!(test.check(), [show(1)]);
            (0..5).for_each(|_| assert_eq!(test.check(), []));
            test.set(1, Some(Status::Idle));
            assert_eq!(test.check(), [remove(1)]);
            assert_eq!(test.check(), []);
        }
    }

    #[test]
    fn several_agents_have_their_own_notifications() {
        let mut test = Test::new();
        test.set(1, Some(Status::Waiting));
        test.set(2, Some(Status::Waiting));
        assert_eq!(test.check(), [show(1), show(2)]);
        test.set(2, Some(Status::Working));
        assert_eq!(test.check(), [remove(2)]);
        test.model.close(1);
        let requests: Vec<_> = (0..CHECKS).flat_map(|_| test.check()).collect();
        assert_eq!(requests, [remove(1)]);
    }

    #[test]
    fn a_status_that_is_missing_for_a_moment_changes_nothing() {
        let mut test = Test::new();
        test.set(1, Some(Status::Waiting));
        assert_eq!(test.check(), [show(1)]);
        for _ in 0..3 {
            test.set(1, None);
            (1..CHECKS).for_each(|_| assert_eq!(test.check(), []));
            test.set(1, Some(Status::Waiting));
            assert_eq!(test.check(), []);
        }
        // Also when the whole agent is missing.
        test.model.pane_mut(1).unwrap().agent = false;
        assert_eq!(test.check(), []);
        test.model.pane_mut(1).unwrap().agent = true;
        assert_eq!(test.check(), []);

        test.set(1, None);
        let requests: Vec<_> = (0..5).map(|_| test.check().len()).collect();
        assert_eq!(requests, [0, 0, 1, 0, 0], "no longer known to wait");
    }

    #[test]
    fn agents_that_wait_at_the_start_are_not_new() {
        let mut test = Test::starting();
        test.set(1, Some(Status::Waiting));
        // The status of this one is missing at first.
        test.set(2, None);
        assert_eq!(test.check(), []);
        test.set(2, Some(Status::Waiting));
        (0..5).for_each(|_| assert_eq!(test.check(), []));
        test.set(1, Some(Status::Working));
        assert_eq!(test.check(), []);
        test.set(1, Some(Status::Waiting));
        assert_eq!(test.check(), [show(1)]);

        // One that is seen working starts to wait, however early.
        let mut test = Test::starting();
        assert_eq!(test.check(), []);
        test.set(1, Some(Status::Waiting));
        assert_eq!(test.check(), [show(1)]);
    }

    #[test]
    fn the_switch_removes_notifications_and_shows_none() {
        let mut test = Test::new();
        test.set(1, Some(Status::Waiting));
        assert_eq!(test.check(), [show(1)]);
        test.enabled = false;
        assert_eq!(test.check(), [remove(1)]);
        test.set(2, Some(Status::Waiting));
        assert_eq!(test.check(), []);
        test.enabled = true;
        assert_eq!(test.check(), [], "both have been waiting before");
        test.set(2, Some(Status::Working));
        assert_eq!(test.check(), []);
        test.set(2, Some(Status::Waiting));
        assert_eq!(test.check(), [show(2)]);
    }

    #[test]
    fn notifies_about_background_sessions_that_can_be_opened() {
        let mut test = Test::new();
        let agent = |label: &str, place, job: Option<&str>| OtherAgent {
            label: label.into(),
            status: Some(Status::Waiting),
            place,
            job: job.map(str::to_owned),
            cwd: None,
        };
        test.model.others = vec![
            agent("a", Place::Background, Some("aaaa1111")),
            agent("b", Place::Background, None),
            agent("c", Place::Terminal, None),
        ];
        // In an instance that leaves them to another one.
        test.notifications.update(&test.model, false, false, true);
        let job = Agent::Job("aaaa1111".into());
        assert_eq!(test.check(), [Request::Show { agent: job.clone(), name: "a".into() }]);
        test.model.others.clear();
        let requests: Vec<_> = (0..CHECKS).flat_map(|_| test.check()).collect();
        assert_eq!(requests, [Request::Remove(job)]);
    }

    #[test]
    fn ids_of_another_run_mean_nothing() {
        for agent in [Agent::Pane(12), Agent::Job("aaaa1111".into())] {
            assert_eq!(Agent::from_id(&agent.id("34"), "34"), Some(agent.clone()));
            assert_eq!(Agent::from_id(&agent.id("34"), "3"), None);
            assert_eq!(Agent::from_id(&agent.id("3"), "34"), None);
        }
        for id in ["", "34", "34/pane", "34/pane/x", "34/other/1"] {
            assert_eq!(Agent::from_id(id, "34"), None, "{id}");
        }
    }

    /// The tests run outside a bundle, where asking macOS for the center would end the program.
    #[test]
    fn there_is_no_center_outside_a_bundle() {
        assert!(Center::new(|| ()).is_none());
    }
}
