//! What the console says about a node. No I/O here.

use serde::{Deserialize, Serialize};

/// Whether being off is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Always,
    OnDemand,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Always => "always",
            Mode::OnDemand => "on_demand",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    Starting,
    Stopping,
    Rebooting,
}

impl Transition {
    pub fn as_str(self) -> &'static str {
        match self {
            Transition::Starting => "starting",
            Transition::Stopping => "stopping",
            Transition::Rebooting => "rebooting",
        }
    }

    pub fn from_name(name: &str) -> Option<Transition> {
        [Self::Starting, Self::Stopping, Self::Rebooting]
            .into_iter()
            .find(|transition| transition.as_str() == name)
    }
}

/// The node answers, but Rookery cannot use it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "problem", content = "message", rename_all = "snake_case")]
pub enum Problem {
    Unauthorized,
    Forbidden(String),
    FingerprintChanged(String),
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    ProbeOk { uptime: u64 },
    ProbeUnreachable,
    ProbeRejected(Problem),
    Requested(Transition),
    Dismissed,
    ModeChanged(Mode),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum View {
    Checking,
    Online { warning: Option<Warning> },
    Off,
    StoppedByUser,
    Starting,
    Stopping,
    Rebooting,
    Error(ErrorReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    /// A shutdown or a reboot was requested, but the node never stopped.
    StillRunning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ErrorReason {
    Unreachable,
    StartTimeout,
    RebootTimeout,
    Problem(Problem),
}

/// The part that survives a restart of Rookery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub stopped_by_user: bool,
    pub transition: Option<(Transition, i64)>,
    pub start_failed: bool,
}

/// Failed polls in a row before a node counts as unreachable.
const FAILURES: u8 = 3;
/// Seconds allowed for a power-on, a shutdown or a reboot.
const LIMIT: i64 = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Reach {
    Unknown,
    Up,
    Down,
    Rejected(Problem),
}

#[derive(Clone, Debug)]
pub struct NodeState {
    mode: Mode,
    reach: Reach,
    failures: u8,
    transition: Option<(Transition, i64)>,
    /// The last shutdown was requested here. The view uses it only for `Mode::Always`.
    stopped_by_user: bool,
    start_failed: bool,
    reboot_failed: bool,
    warning: Option<Warning>,
}

impl NodeState {
    pub fn restore(mode: Mode, saved: Saved) -> NodeState {
        NodeState {
            mode,
            reach: Reach::Unknown,
            failures: 0,
            transition: saved.transition,
            stopped_by_user: saved.stopped_by_user,
            start_failed: saved.start_failed,
            reboot_failed: false,
            warning: None,
        }
    }

    pub fn saved(&self) -> Saved {
        Saved {
            stopped_by_user: self.stopped_by_user,
            transition: self.transition,
            start_failed: self.start_failed,
        }
    }

    pub fn apply(&mut self, event: Event, now: i64) {
        if let Some((_, since)) = &mut self.transition {
            // The clock went back: measuring from the old time would never end.
            *since = now.min(*since);
        }
        match event {
            Event::ProbeOk { uptime } => self.answered(uptime, now),
            Event::ProbeUnreachable => self.failed(),
            Event::ProbeRejected(problem) => {
                self.failures = 0;
                self.reach = Reach::Rejected(problem);
            }
            Event::Requested(transition) => {
                self.failures = 0;
                self.transition = Some((transition, now));
                self.stopped_by_user = false;
                self.clear_alerts();
            }
            Event::Dismissed => {
                if self.warning.is_some() {
                    self.transition = None;
                }
                self.clear_alerts();
            }
            Event::ModeChanged(mode) => self.mode = mode,
        }
        self.check_limit(now);
    }

    pub fn view(&self) -> View {
        match self.transition {
            Some((Transition::Starting, _)) => return View::Starting,
            // After the limit the stop is a warning, but it can still happen.
            Some((Transition::Stopping, _)) if self.warning.is_none() => return View::Stopping,
            Some((Transition::Rebooting, _)) => return View::Rebooting,
            _ => {}
        }
        match &self.reach {
            Reach::Up => View::Online {
                warning: self.warning,
            },
            Reach::Rejected(problem) => View::Error(ErrorReason::Problem(problem.clone())),
            _ if self.start_failed => View::Error(ErrorReason::StartTimeout),
            _ if self.reboot_failed => View::Error(ErrorReason::RebootTimeout),
            Reach::Unknown => View::Checking,
            Reach::Down => match self.mode {
                Mode::OnDemand => View::Off,
                Mode::Always if self.stopped_by_user => View::StoppedByUser,
                Mode::Always => View::Error(ErrorReason::Unreachable),
            },
        }
    }

    fn answered(&mut self, uptime: u64, now: i64) {
        self.failures = 0;
        self.reach = Reach::Up;
        self.start_failed = false;
        self.reboot_failed = false;
        self.stopped_by_user = false;
        if let Some((transition, since)) = self.transition {
            let restarted = i64::try_from(uptime).is_ok_and(|uptime| uptime < now - since);
            if transition == Transition::Starting || restarted {
                self.transition = None;
                self.warning = None;
            }
        }
    }

    fn failed(&mut self) {
        self.failures = self.failures.saturating_add(1);
        if self.failures < FAILURES {
            return;
        }
        self.reach = Reach::Down;
        self.warning = None;
        if matches!(self.transition, Some((Transition::Stopping, _))) {
            self.transition = None;
            self.stopped_by_user = true;
        }
    }

    fn check_limit(&mut self, now: i64) {
        let Some((transition, since)) = self.transition else {
            return;
        };
        if now - since < LIMIT {
            return;
        }
        // One or two failures leave the answer open, so a shutdown waits for the third.
        let answering = self.failures == 0 && self.reach == Reach::Up;
        match transition {
            Transition::Stopping if self.failures > 0 || self.reach == Reach::Unknown => return,
            Transition::Stopping if answering => {
                self.warning = Some(Warning::StillRunning);
                return;
            }
            Transition::Rebooting if answering => self.warning = Some(Warning::StillRunning),
            Transition::Starting => self.start_failed = true,
            Transition::Rebooting => self.reboot_failed = true,
            Transition::Stopping => {}
        }
        if self.failures > 0 {
            self.reach = Reach::Down;
        }
        self.transition = None;
    }

    fn clear_alerts(&mut self) {
        self.start_failed = false;
        self.reboot_failed = false;
        self.warning = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000;
    const OK: Event = Event::ProbeOk { uptime: 1000 };
    const ONLINE: View = View::Online { warning: None };
    const STILL_RUNNING: View = View::Online {
        warning: Some(Warning::StillRunning),
    };

    struct Node {
        state: NodeState,
        now: i64,
    }

    impl Node {
        fn new(mode: Mode) -> Node {
            Node {
                state: NodeState::restore(mode, Saved::default()),
                now: T0,
            }
        }

        fn online(mode: Mode) -> Node {
            let mut node = Node::new(mode);
            assert_eq!(node.after(0, OK), ONLINE);
            node
        }

        /// Applies `event` after some seconds and returns what is shown.
        fn after(&mut self, seconds: i64, event: Event) -> View {
            self.now += seconds;
            self.state.apply(event, self.now);
            self.state.view()
        }

        fn fail(&mut self, times: usize) -> View {
            for _ in 0..times {
                self.after(10, Event::ProbeUnreachable);
            }
            self.state.view()
        }

        fn request(&mut self, transition: Transition) -> View {
            self.after(0, Event::Requested(transition))
        }

        fn restart_rookery(&mut self, mode: Mode) {
            self.state = NodeState::restore(mode, self.state.saved());
        }
    }

    fn error(reason: ErrorReason) -> View {
        View::Error(reason)
    }

    #[test]
    fn checking_until_the_first_success_or_third_failure() {
        let mut node = Node::new(Mode::Always);
        assert_eq!(node.state.view(), View::Checking);
        assert_eq!(node.fail(2), View::Checking);
        assert_eq!(node.after(10, OK), ONLINE);
    }

    #[test]
    fn one_or_two_failures_change_nothing() {
        let mut node = Node::online(Mode::Always);
        assert_eq!(node.fail(2), ONLINE);
        assert_eq!(node.after(10, OK), ONLINE);
        assert_eq!(node.fail(2), ONLINE);
    }

    #[test]
    fn third_failure_is_an_error_when_always_on() {
        let mut node = Node::online(Mode::Always);
        assert_eq!(node.fail(3), error(ErrorReason::Unreachable));
        assert_eq!(node.after(10, OK), ONLINE);
    }

    #[test]
    fn third_failure_is_off_when_on_demand() {
        assert_eq!(Node::online(Mode::OnDemand).fail(3), View::Off);
    }

    #[test]
    fn rejection_is_an_error_in_every_mode() {
        for mode in [Mode::Always, Mode::OnDemand] {
            let mut node = Node::online(mode);
            node.fail(2);
            let view = node.after(10, Event::ProbeRejected(Problem::Unauthorized));
            let expected = error(ErrorReason::Problem(Problem::Unauthorized));
            assert_eq!(view, expected);
            assert_eq!(node.fail(2), expected);
        }
    }

    #[test]
    fn start_ends_when_the_node_answers() {
        let mut node = Node::online(Mode::OnDemand);
        node.fail(3);
        assert_eq!(node.request(Transition::Starting), View::Starting);
        assert_eq!(node.fail(5), View::Starting);
        assert_eq!(node.after(10, OK), ONLINE);
    }

    #[test]
    fn start_fails_after_five_minutes_in_every_mode() {
        for mode in [Mode::Always, Mode::OnDemand] {
            let mut node = Node::online(mode);
            node.fail(3);
            node.request(Transition::Starting);
            assert_eq!(node.after(299, Event::ProbeUnreachable), View::Starting);
            let view = node.after(1, Event::ProbeUnreachable);
            assert_eq!(view, error(ErrorReason::StartTimeout));
            assert_eq!(node.fail(5), error(ErrorReason::StartTimeout));
            node.restart_rookery(mode);
            assert_eq!(node.state.view(), error(ErrorReason::StartTimeout));
            assert_eq!(node.after(10, OK), ONLINE);
        }
    }

    #[test]
    fn stop_ends_at_the_third_failure() {
        let mut node = Node::online(Mode::Always);
        node.fail(2);
        assert_eq!(node.request(Transition::Stopping), View::Stopping);
        assert_eq!(node.fail(2), View::Stopping);
        assert_eq!(node.fail(1), View::StoppedByUser);
        assert_eq!(node.after(10, OK), ONLINE);
        assert_eq!(node.fail(3), error(ErrorReason::Unreachable));

        let mut node = Node::online(Mode::OnDemand);
        node.request(Transition::Stopping);
        assert_eq!(node.fail(3), View::Off);
        let view = node.after(0, Event::ModeChanged(Mode::Always));
        assert_eq!(view, View::StoppedByUser);
    }

    #[test]
    fn stop_that_never_happens_is_a_warning() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        assert_eq!(node.after(299, OK), View::Stopping);
        assert_eq!(node.after(1, OK), STILL_RUNNING);
        assert_eq!(node.after(10, OK), STILL_RUNNING);
        // The guests can take longer than that to stop.
        assert_eq!(node.fail(2), STILL_RUNNING);
        assert_eq!(node.fail(1), View::StoppedByUser);
    }

    #[test]
    fn dismissing_the_warning_forgets_the_stop() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        node.after(300, OK);
        assert_eq!(node.after(0, Event::Dismissed), ONLINE);
        assert_eq!(node.after(10, OK), ONLINE);
        assert_eq!(node.fail(3), error(ErrorReason::Unreachable));
    }

    #[test]
    fn late_restart_clears_the_warning() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        assert_eq!(node.after(300, OK), STILL_RUNNING);
        assert_eq!(node.after(60, Event::ProbeOk { uptime: 5 }), ONLINE);
    }

    #[test]
    fn slow_stop_is_not_cut_short() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        node.after(290, OK);
        assert_eq!(node.fail(2), View::Stopping);
        assert_eq!(node.fail(1), View::StoppedByUser);
    }

    #[test]
    fn reboot_ends_when_the_uptime_restarts() {
        let mut node = Node::online(Mode::Always);
        assert_eq!(node.request(Transition::Rebooting), View::Rebooting);
        assert_eq!(
            node.after(10, Event::ProbeOk { uptime: 1010 }),
            View::Rebooting
        );
        assert_eq!(node.fail(4), View::Rebooting);
        assert_eq!(node.after(10, Event::ProbeOk { uptime: 5 }), ONLINE);
    }

    #[test]
    fn reboot_fails_after_five_minutes() {
        for mode in [Mode::Always, Mode::OnDemand] {
            let mut node = Node::online(mode);
            node.request(Transition::Rebooting);
            let view = node.after(300, Event::ProbeUnreachable);
            assert_eq!(view, error(ErrorReason::RebootTimeout));
            assert_eq!(node.fail(5), error(ErrorReason::RebootTimeout));
            assert_eq!(node.after(10, OK), ONLINE);
        }
    }

    #[test]
    fn reboot_that_never_happens_is_a_warning() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Rebooting);
        assert_eq!(
            node.after(300, Event::ProbeOk { uptime: 1300 }),
            STILL_RUNNING
        );
    }

    #[test]
    fn rejection_waits_for_the_end_of_a_transition() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Rebooting);
        let rejected = Event::ProbeRejected(Problem::Unauthorized);
        assert_eq!(node.after(10, rejected.clone()), View::Rebooting);
        assert_eq!(
            node.after(290, rejected),
            error(ErrorReason::Problem(Problem::Unauthorized))
        );
    }

    #[test]
    fn dismiss_returns_to_the_normal_rule() {
        for (mode, expected) in [
            (Mode::OnDemand, View::Off),
            (Mode::Always, error(ErrorReason::Unreachable)),
        ] {
            for transition in [Transition::Starting, Transition::Rebooting] {
                let mut node = Node::online(mode);
                node.fail(3);
                node.request(transition);
                node.fail(3);
                node.after(300, Event::ProbeUnreachable);
                assert_eq!(node.after(0, Event::Dismissed), expected);
            }
        }
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        node.after(300, OK);
        assert_eq!(node.after(0, Event::Dismissed), ONLINE);
    }

    #[test]
    fn intent_survives_restore() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        node.fail(3);
        node.restart_rookery(Mode::Always);
        assert_eq!(node.state.view(), View::Checking);
        assert_eq!(node.fail(3), View::StoppedByUser);
    }

    #[test]
    fn start_continues_after_restore() {
        let mut node = Node::online(Mode::OnDemand);
        node.fail(3);
        node.request(Transition::Starting);
        node.restart_rookery(Mode::OnDemand);
        assert_eq!(node.state.view(), View::Starting);
        let view = node.after(300, Event::ProbeUnreachable);
        assert_eq!(view, error(ErrorReason::StartTimeout));
    }

    #[test]
    fn node_hosting_rookery_comes_back_without_warnings() {
        let mut node = Node::online(Mode::Always);
        node.request(Transition::Stopping);
        node.restart_rookery(Mode::Always);
        assert_eq!(node.after(8 * 3600, Event::ProbeOk { uptime: 60 }), ONLINE);
    }

    #[test]
    fn clock_going_back_restarts_the_limit() {
        let mut node = Node::online(Mode::OnDemand);
        node.fail(3);
        node.request(Transition::Starting);
        assert_eq!(node.after(-86_400, Event::ProbeUnreachable), View::Starting);
        assert_eq!(node.after(299, Event::ProbeUnreachable), View::Starting);
        let view = node.after(1, Event::ProbeUnreachable);
        assert_eq!(view, error(ErrorReason::StartTimeout));
    }

    #[test]
    fn views_have_a_flat_json_form() {
        let json = |view: View| serde_json::to_string(&view).unwrap();
        assert_eq!(json(View::StoppedByUser), r#"{"state":"stopped_by_user"}"#);
        assert_eq!(
            json(STILL_RUNNING),
            r#"{"state":"online","warning":"still_running"}"#
        );
        let problem = Problem::Other("text".to_owned());
        assert_eq!(
            json(error(ErrorReason::Problem(problem))),
            r#"{"state":"error","reason":"problem","problem":"other","message":"text"}"#
        );
    }
}
