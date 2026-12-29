//! Auto selection over `/dash/auto/options`, `/dash/auto/selected` and the `auto.select` command.
//! The robot holds the choice; this only sends what the user taps and says honestly whether the
//! robot took it. "Confirmed" needs both the ack of that very command and the robot's selected
//! auto agreeing. Nothing is persisted, re-applied or sent on its own (section 11).

use super::command::{self, Answer, CmdSink, Commander, NotSent, Sent};
use super::model::DashModel;
use super::wire::{self, AckResult, DriveState};

/// The list's "No Auto" row; `""` on the wire.
pub const NONE: &str = "NONE";

/// Exact name first, then a trimmed case-insensitive match.
pub fn find_match<'a, S: AsRef<str>>(candidate: &str, list: &'a [S]) -> Option<&'a str> {
    let c = candidate.trim();
    if c.is_empty() {
        return None;
    }
    if let Some(n) = list.iter().find(|n| n.as_ref() == c) {
        return Some(n.as_ref());
    }
    let lc = c.to_lowercase();
    list.iter()
        .map(AsRef::as_ref)
        .find(|n| n.trim().to_lowercase() == lc)
}

/// What `auto.select` takes: `""` for No Auto.
pub fn wire_name(choice: &str) -> String {
    let t = choice.trim();
    if t.eq_ignore_ascii_case(NONE) {
        String::new()
    } else {
        t.to_owned()
    }
}

fn list_name(robot: &str) -> String {
    let t = robot.trim();
    if t.is_empty() || t.eq_ignore_ascii_case(NONE) {
        NONE.to_owned()
    } else {
        t.to_owned()
    }
}

pub fn same_auto(a: &str, b: &str) -> bool {
    list_name(a).to_lowercase() == list_name(b).to_lowercase()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Validity {
    Ok,
    Unknown,
    NotOnRobot,
}

impl Validity {
    pub fn text(self) -> &'static str {
        match self {
            Validity::NotOnRobot => "Not in the robot's auto list",
            Validity::Ok | Validity::Unknown => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No link: the robot's last known auto, if any.
    NoLink(Option<String>),
    /// The robot does not publish `/dash/auto/options`.
    Unavailable,
    Nothing,
    /// The robot's auto, chosen elsewhere or before this run.
    Robot(String),
    Confirmed(String),
    Sending(String),
    /// Acked as applied, `/dash/auto/selected` not there yet.
    Applied(String),
    Mismatch {
        choice: String,
        robot: String,
    },
    Refused {
        choice: String,
        result: AckResult,
    },
    NoAnswer(String),
    RestartedBeforeAnswer(String),
    NotSent(String),
    /// The robot restarted and lost what this dashboard had confirmed.
    Restarted {
        was: String,
        now: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectButton {
    pub text: &'static str,
    pub enabled: bool,
    pub selected: bool,
    pub retry: bool,
}

#[derive(Clone, Debug)]
struct Attempt {
    choice: String,
    sent: Result<Sent, NotSent>,
    answer: Answer,
}

#[derive(Clone, Debug)]
pub struct AutoSelect {
    pub names: Vec<String>,
    commander: Commander,
    attempt: Option<Attempt>,
    confirmed: Option<String>,
    restarts_seen: u32,
    restart_unchecked: bool,
    restarted_from: Option<String>,
}

impl AutoSelect {
    pub fn new(commander: Commander) -> Self {
        Self {
            names: Vec::new(),
            commander,
            attempt: None,
            confirmed: None,
            restarts_seen: 0,
            restart_unchecked: false,
            restarted_from: None,
        }
    }

    /// Its nonce sequence, to build an [`super::fsd::FsdCommands`] that shares it.
    pub fn commander(&self) -> &Commander {
        &self.commander
    }

    pub fn set_library(&mut self, names: Vec<String>) {
        self.names = names;
    }

    /// The robot's selected auto as a list name ([`NONE`] for none), `None` while unknown.
    pub fn robot_auto(&self, m: &DashModel) -> Option<String> {
        m.auto_selected().map(|s| {
            let s = list_name(s);
            self.known(&s).unwrap_or(s)
        })
    }

    fn robot_auto_live(&self, m: &DashModel) -> Option<String> {
        self.robot_auto(m).filter(|_| m.auto_selected_live())
    }

    fn known(&self, name: &str) -> Option<String> {
        if name == NONE {
            return Some(NONE.to_owned());
        }
        find_match(name, &self.names).map(str::to_owned)
    }

    pub fn robot_only_names(&self, m: &DashModel) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for n in m.auto_options().unwrap_or_default() {
            let t = n.trim();
            if !t.is_empty()
                && !t.eq_ignore_ascii_case(NONE)
                && find_match(t, &self.names).is_none()
                && find_match(t, &out).is_none()
            {
                out.push(t.to_owned());
            }
        }
        out
    }

    pub fn locked(&self, m: &DashModel) -> bool {
        m.drive_state().is_some_and(|s| s != DriveState::Parked)
    }

    pub fn validity(&self, m: &DashModel, name: &str) -> Validity {
        if name == NONE {
            return Validity::Ok;
        }
        if name.is_empty() || !m.auto_live() {
            return Validity::Unknown;
        }
        match find_match(name, m.auto_options().unwrap_or_default()) {
            Some(_) => Validity::Ok,
            None => Validity::NotOnRobot,
        }
    }

    /// The auto just tapped while the robot has not answered, else the robot's.
    pub fn active_name(&self, m: &DashModel) -> String {
        if let Some(a) = self
            .attempt
            .as_ref()
            .filter(|a| a.answer == Answer::Waiting)
        {
            return a.choice.clone();
        }
        self.robot_auto(m).unwrap_or_default()
    }

    pub fn pending(&self) -> Option<&str> {
        self.attempt
            .as_ref()
            .filter(|a| a.sent.is_ok() && a.answer == Answer::Waiting)
            .map(|a| a.choice.as_str())
    }

    pub fn robot_has(&self, m: &DashModel, name: &str) -> bool {
        !name.is_empty() && self.robot_auto_live(m).is_some_and(|r| same_auto(&r, name))
    }

    /// The auto this dashboard last asked for, when the robot does not list it.
    pub fn missing_on_robot(&self, m: &DashModel) -> Option<String> {
        let choice = &self.attempt.as_ref()?.choice;
        (self.validity(m, choice) == Validity::NotOnRobot).then(|| choice.clone())
    }

    /// Sends the tap at once, or records why not. A tap on the same auto again is a new command
    /// with a new nonce.
    pub fn select(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        choice: &str,
        now_us: i64,
    ) -> bool {
        let choice = list_name(choice);
        if self.locked(m) {
            return false;
        }
        let args = [wire_name(&choice)];
        let sent = self
            .commander
            .send(sink, m, wire::AUTO_SELECT, &args, now_us, None);
        self.restarted_from = None;
        self.attempt = Some(Attempt {
            choice,
            sent,
            answer: Answer::Waiting,
        });
        sent.is_ok()
    }

    pub fn update(&mut self, m: &DashModel, now_us: i64) {
        if m.restarts() != self.restarts_seen {
            self.restarts_seen = m.restarts();
            self.restart_unchecked = self.confirmed.is_some();
        }
        if let Some(a) = &mut self.attempt
            && let Ok(sent) = &a.sent
            && a.answer == Answer::Waiting
        {
            a.answer = command::answer(sent, m, now_us);
        }
        let robot = self.robot_auto_live(m);
        if let Some(a) = &self.attempt
            && a.answer == Answer::Acked(AckResult::Applied)
            && robot.as_deref().is_some_and(|r| same_auto(r, &a.choice))
        {
            self.confirmed = Some(a.choice.clone());
            self.attempt = None;
        }
        if self.restart_unchecked
            && let Some(robot) = &robot
        {
            self.restart_unchecked = false;
            if let Some(was) = self.confirmed.as_ref().filter(|was| !same_auto(was, robot)) {
                self.restarted_from = Some(was.clone());
            }
        }
        if let (Some(was), Some(robot)) = (&self.restarted_from, &robot)
            && same_auto(was, robot)
        {
            self.restarted_from = None;
        }
    }

    pub fn status(&self, m: &DashModel, now_us: i64) -> Status {
        if !m.connected() || m.hello().is_none() {
            return Status::NoLink(self.robot_auto(m));
        }
        let robot = self.robot_auto_live(m);
        if let (Some(was), Some(now)) = (&self.restarted_from, &robot) {
            return Status::Restarted {
                was: was.clone(),
                now: now.clone(),
            };
        }
        if let Some(a) = &self.attempt {
            let choice = a.choice.clone();
            return match (&a.sent, a.answer) {
                (Err(_), _) => Status::NotSent(choice),
                (Ok(_), Answer::Waiting) => Status::Sending(choice),
                (Ok(sent), Answer::Acked(AckResult::Applied)) => match robot {
                    Some(r) if same_auto(&r, &choice) => Status::Confirmed(choice),
                    _ if now_us - sent.at_us < command::ACK_TIMEOUT_US => Status::Applied(choice),
                    r => Status::Mismatch {
                        choice,
                        robot: r.unwrap_or_else(|| NONE.to_owned()),
                    },
                },
                (Ok(_), Answer::Acked(result)) => Status::Refused { choice, result },
                (Ok(_), Answer::NoAnswer) => Status::NoAnswer(choice),
                (Ok(_), Answer::RobotRestarted) => Status::RestartedBeforeAnswer(choice),
            };
        }
        if !m.auto_live() {
            return Status::Unavailable;
        }
        match robot {
            Some(r) if self.confirmed.as_deref().is_some_and(|c| same_auto(c, &r)) => {
                Status::Confirmed(r)
            }
            Some(r) => Status::Robot(r),
            None => Status::Nothing,
        }
    }

    pub fn button_for(&self, m: &DashModel, view: &str, now_us: i64) -> SelectButton {
        let status = self.status(m, now_us);
        let failed_on_view = match &status {
            Status::Refused { choice, .. }
            | Status::Mismatch { choice, .. }
            | Status::NoAnswer(choice)
            | Status::RestartedBeforeAnswer(choice)
            | Status::NotSent(choice) => same_auto(choice, view),
            _ => false,
        };
        let pending = self.pending();
        let active = !view.is_empty() && same_auto(&self.active_name(m), view);
        let offered = m.is_live() && m.auto_live();
        let (text, enabled) = if pending.is_some_and(|p| same_auto(p, view)) {
            ("Selecting...", false)
        } else if !offered {
            ("Select", false)
        } else if self.locked(m) {
            ("Locked: Robot Not Parked", false)
        } else if failed_on_view {
            ("Retry", true)
        } else if active {
            ("Selected", pending.is_none())
        } else {
            ("Select", pending.is_none())
        };
        SelectButton {
            text,
            enabled: enabled && !view.is_empty(),
            selected: active,
            retry: failed_on_view,
        }
    }

    /// Fixtures only: shows an attempt in a given state without the robot that would cause it.
    pub fn force_attempt(&mut self, choice: &str, answer: Answer, boot_id: i64, now_us: i64) {
        self.attempt = Some(Attempt {
            choice: list_name(choice),
            sent: Ok(Sent {
                nonce: 0,
                boot_id,
                at_us: now_us,
            }),
            answer,
        });
    }

    /// Fixtures only.
    pub fn force_restart(&mut self, was: &str) {
        self.confirmed = Some(was.to_owned());
        self.restarted_from = Some(was.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::command::ACK_TIMEOUT_US;
    use crate::dash::model::Sample;
    use crate::dash::wire::{Ack, DashMotion, DashState, Drive, Hello};

    const NAMES: [&str; 3] = ["Left", "Right", "Stay"];

    /// The robot of the PR's `DashCommandHandler`: applies only when parked and listed, acks
    /// every command, and answers a repeated nonce 1.
    struct Robot {
        model: DashModel,
        boot_id: i64,
        options: Vec<String>,
        selected: String,
        drive: DriveState,
        inbox: Vec<Vec<String>>,
        applied: Vec<i64>,
        answers: bool,
        last_cmd: Option<Vec<String>>,
        delivered: usize,
    }

    impl CmdSink for Robot {
        fn send_cmd(&mut self, value: Vec<String>, _: Option<std::time::Instant>) -> bool {
            if self.last_cmd.as_ref() != Some(&value) {
                self.inbox.push(value.clone());
                self.delivered += 1;
            }
            self.last_cmd = Some(value);
            true
        }
    }

    impl Robot {
        fn new() -> Self {
            let mut r = Self {
                model: DashModel::new(),
                boot_id: 100,
                options: NAMES.iter().map(|s| s.to_string()).collect(),
                selected: String::new(),
                drive: DriveState::Parked,
                inbox: Vec::new(),
                applied: Vec::new(),
                answers: true,
                last_cmd: None,
                delivered: 0,
            };
            r.connect();
            r
        }

        fn connect(&mut self) {
            self.model.set_connected(true);
            self.publish_all();
        }

        fn publish_all(&mut self) {
            let hello = Hello {
                core_major: 1,
                core_minor: 0,
                season: 2027,
                game_rev: 0,
                boot_id: self.boot_id,
                caps: 0,
            };
            self.model.apply(Sample::Hello(hello), 0);
            self.model.apply(
                Sample::State(DashState {
                    drive: Drive::Known(self.drive),
                    is_red: None,
                }),
                0,
            );
            self.model.apply(Sample::Motion(DashMotion::default()), 0);
            self.model
                .apply(Sample::AutoOptions(self.options.clone()), 0);
            self.model
                .apply(Sample::AutoSelected(self.selected.clone()), 0);
        }

        fn run_loop(&mut self) {
            for cmd in std::mem::take(&mut self.inbox) {
                let c = wire::Cmd::decode(&cmd).unwrap();
                let result = if c.boot_id != self.boot_id {
                    4
                } else if self.applied.contains(&c.nonce) {
                    1
                } else if c.name != wire::AUTO_SELECT {
                    3
                } else if c.args.len() != 1
                    || !(c.args[0].is_empty() || self.options.contains(&c.args[0]))
                {
                    2
                } else if self.drive != DriveState::Parked {
                    1
                } else {
                    self.selected = c.args[0].clone();
                    self.applied.push(c.nonce);
                    0
                };
                if self.answers {
                    self.model
                        .apply(Sample::AutoSelected(self.selected.clone()), 0);
                    self.model.apply(
                        Sample::Ack(Ack {
                            nonce: c.nonce,
                            result: AckResult::from_wire(result),
                        }),
                        0,
                    );
                }
            }
        }
    }

    fn select() -> AutoSelect {
        let mut s = AutoSelect::new(Commander::new(500));
        s.set_library(NAMES.iter().map(|s| s.to_string()).collect());
        s
    }

    fn tap(s: &mut AutoSelect, r: &mut Robot, choice: &str, now: i64) -> bool {
        let model = r.model.clone();
        s.select(r, &model, choice, now)
    }

    #[test]
    fn confirmed_needs_the_ack_and_the_robots_selected_auto() {
        let mut r = Robot::new();
        let mut s = select();
        assert_eq!(s.status(&r.model, 0), Status::Robot(NONE.into()));
        assert!(tap(&mut s, &mut r, "Left", 0));
        s.update(&r.model, 1);
        assert_eq!(s.status(&r.model, 1), Status::Sending("Left".into()));
        assert_eq!(s.button_for(&r.model, "Left", 1).text, "Selecting...");
        assert_eq!(s.active_name(&r.model), "Left");
        r.run_loop();
        s.update(&r.model, 2);
        assert_eq!(s.status(&r.model, 2), Status::Confirmed("Left".into()));
        assert_eq!(s.button_for(&r.model, "Left", 2).text, "Selected");
        assert!(s.robot_has(&r.model, "Left"));
    }

    #[test]
    fn an_identical_retry_reaches_the_robot_and_is_acked() {
        let mut r = Robot::new();
        r.answers = false;
        let mut s = select();
        tap(&mut s, &mut r, "Right", 0);
        r.run_loop();
        s.update(&r.model, ACK_TIMEOUT_US);
        assert_eq!(
            s.status(&r.model, ACK_TIMEOUT_US),
            Status::NoAnswer("Right".into())
        );
        let button = s.button_for(&r.model, "Right", ACK_TIMEOUT_US);
        assert_eq!(
            (button.text, button.enabled, button.retry),
            ("Retry", true, true)
        );

        r.answers = true;
        tap(&mut s, &mut r, "Right", 2 * ACK_TIMEOUT_US);
        assert_eq!(
            r.delivered, 2,
            "the retry is a new value, so NT does not drop it"
        );
        r.run_loop();
        s.update(&r.model, 2 * ACK_TIMEOUT_US + 1);
        assert_eq!(
            s.status(&r.model, 2 * ACK_TIMEOUT_US + 1),
            Status::Confirmed("Right".into())
        );

        tap(&mut s, &mut r, "Right", 3 * ACK_TIMEOUT_US);
        assert_eq!(r.delivered, 3);
        r.run_loop();
        s.update(&r.model, 3 * ACK_TIMEOUT_US + 1);
        assert_eq!(
            s.status(&r.model, 3 * ACK_TIMEOUT_US + 1),
            Status::Confirmed("Right".into())
        );
        assert_eq!(r.applied.len(), 3, "each tap applied once");
    }

    #[test]
    fn refusals_are_shown_as_refusals() {
        let mut r = Robot::new();
        let mut s = select();
        r.drive = DriveState::Human;
        r.publish_all();
        assert!(s.locked(&r.model));
        assert!(!tap(&mut s, &mut r, "Left", 0), "locked unless parked");
        assert_eq!(
            s.button_for(&r.model, "Left", 0).text,
            "Locked: Robot Not Parked"
        );
        assert!(r.inbox.is_empty());

        r.drive = DriveState::Parked;
        r.publish_all();
        r.options = vec!["Right".into()];
        tap(&mut s, &mut r, "Left", 0);
        r.run_loop();
        s.update(&r.model, 1);
        assert_eq!(
            s.status(&r.model, 1),
            Status::Refused {
                choice: "Left".into(),
                result: AckResult::BadArguments
            }
        );
        r.publish_all();
        assert_eq!(s.missing_on_robot(&r.model).as_deref(), Some("Left"));
        assert_eq!(s.validity(&r.model, "Left"), Validity::NotOnRobot);
        assert_eq!(s.validity(&r.model, "Right"), Validity::Ok);
    }

    #[test]
    fn no_auto_is_an_empty_name_on_the_wire() {
        let mut r = Robot::new();
        r.selected = "Left".into();
        r.publish_all();
        let mut s = select();
        tap(&mut s, &mut r, NONE, 0);
        assert_eq!(r.inbox[0][2..], ["auto.select".to_string(), String::new()]);
        r.run_loop();
        s.update(&r.model, 1);
        assert_eq!(s.status(&r.model, 1), Status::Confirmed(NONE.into()));
    }

    #[test]
    fn nothing_is_sent_or_queued_without_a_link() {
        let mut r = Robot::new();
        r.model.set_connected(false);
        let mut s = select();
        assert!(!tap(&mut s, &mut r, "Left", 0));
        assert!(r.inbox.is_empty());
        assert_eq!(s.status(&r.model, 0), Status::NoLink(Some(NONE.into())));
        assert!(!s.button_for(&r.model, "Left", 0).enabled);
        r.connect();
        s.update(&r.model, 10);
        assert!(r.inbox.is_empty(), "a reconnect sends nothing");
        assert_eq!(s.status(&r.model, 10), Status::NotSent("Left".into()));
    }

    #[test]
    fn a_restart_before_the_answer_fails_the_command() {
        let mut r = Robot::new();
        r.answers = false;
        let mut s = select();
        tap(&mut s, &mut r, "Left", 0);
        r.model.set_connected(false);
        r.boot_id = 101;
        r.connect();
        s.update(&r.model, 1);
        assert_eq!(
            s.status(&r.model, 1),
            Status::RestartedBeforeAnswer("Left".into())
        );
    }

    #[test]
    fn a_restart_that_lost_the_confirmed_auto_is_highlighted_until_set() {
        let mut r = Robot::new();
        let mut s = select();
        tap(&mut s, &mut r, "Left", 0);
        r.run_loop();
        s.update(&r.model, 1);
        r.model.set_connected(false);
        r.boot_id = 101;
        r.selected = String::new();
        r.connect();
        s.update(&r.model, 2);
        assert_eq!(
            s.status(&r.model, 2),
            Status::Restarted {
                was: "Left".into(),
                now: NONE.into()
            }
        );
        assert!(r.inbox.is_empty(), "it waits for the tap");
        tap(&mut s, &mut r, "Left", 3);
        r.run_loop();
        s.update(&r.model, 4);
        assert_eq!(s.status(&r.model, 4), Status::Confirmed("Left".into()));
    }

    #[test]
    fn a_change_made_elsewhere_shows_the_robots_auto() {
        let mut r = Robot::new();
        let mut s = select();
        tap(&mut s, &mut r, "Left", 0);
        r.run_loop();
        s.update(&r.model, 1);
        r.selected = "Two Piece".into();
        r.options.push("Two Piece".into());
        r.publish_all();
        s.update(&r.model, 2);
        assert_eq!(s.status(&r.model, 2), Status::Robot("Two Piece".into()));
        assert_eq!(s.robot_only_names(&r.model), ["Two Piece"]);
    }

    #[test]
    fn a_robot_without_auto_selection_offers_none() {
        let mut m = DashModel::new();
        m.set_connected(true);
        m.apply(
            Sample::Hello(Hello {
                core_major: 1,
                core_minor: 0,
                season: 2027,
                game_rev: 0,
                boot_id: 1,
                caps: 0,
            }),
            0,
        );
        m.apply(Sample::Motion(DashMotion::default()), 0);
        let s = select();
        assert_eq!(s.status(&m, 0), Status::Unavailable);
        assert!(!s.button_for(&m, "Left", 0).enabled);
        assert_eq!(s.validity(&m, "Left"), Validity::Unknown);
    }

    #[test]
    fn names_match_like_the_library() {
        assert_eq!(find_match(" left ", &NAMES), Some("Left"));
        assert_eq!(find_match("", &NAMES), None);
        assert_eq!(wire_name("none"), "");
        assert_eq!(wire_name(" Left "), "Left");
        assert!(same_auto("", NONE));
        assert!(same_auto("LEFT", "left"));
    }
}
