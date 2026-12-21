//! The values the screens show: the `/dash` model, filled by `nt_source` from a robot, by `demo`,
//! or frozen for a fixture, plus the settings. Screens only read these fields and write the
//! user-facing settings back.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use dash_core::dash::command::CmdSink;
use dash_core::dash::wire::{
    self, Ack, AckResult, CAP_FSD, Cmd, DashClock, DashMotion, DashState, Drive, Hello, Period,
};
use dash_core::dash::{Clock, DashModel, DriveState, RobotView, Sample};
use dash_core::nt;
pub use dash_core::settings::{ConnectionSettings, VisualSettings};

use crate::demo::Moment;
use crate::nt_source::NtLink;
use crate::replay::ReplayState;

const ANSWER_AFTER: Duration = Duration::from_millis(250);
const REMEMBERED_NONCES: usize = 16;

/// What the NT client reports, as a ready connection to the default robot.
fn seed_diagnostics() -> nt::Diagnostics {
    nt::Diagnostics {
        state: nt::State::Ready,
        host: "10.47.65.2".into(),
        port: 5810,
        rtt_us: 3_200,
        ..Default::default()
    }
}

/// The client retrying after the link dropped, for the disconnected fixtures.
pub fn lost_diagnostics(ready: &nt::Diagnostics) -> nt::Diagnostics {
    nt::Diagnostics {
        state: nt::State::Connecting,
        rtt_us: -1,
        attempt: 3,
        attempt_age_s: 0.4,
        reconnects: ready.reconnects + 1,
        last_close: "liveness timeout".into(),
        ..ready.clone()
    }
}

pub fn base_autos() -> Vec<String> {
    [
        "Ball Shooter Left",
        "Ball Shooter Right",
        "Climber Right Left",
        "Climber Right Middle",
        "Climber Right Right",
        "Move Forward And Shoot Center",
        "Move Forward And Shoot Left",
        "Move Forward And Shoot Right",
        "Stay And Shoot",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// The robot behind the demo and the fixtures: its hello, its autos, and the robot PR's
/// `DashCommandHandler` rules for `/dash/cmd`, including that NT drops a value equal to the last.
#[derive(Clone, Debug)]
pub struct MockRobot {
    pub boot_id: i64,
    pub caps: i64,
    pub options: Vec<String>,
    pub selected: String,
    pub answers: bool,
    inbox: Vec<(Vec<String>, Instant)>,
    applied: VecDeque<i64>,
    last_cmd: Option<Vec<String>>,
}

impl MockRobot {
    fn new() -> Self {
        Self {
            boot_id: 123_456_789,
            caps: CAP_FSD,
            options: base_autos(),
            selected: "Ball Shooter Left".into(),
            answers: true,
            inbox: Vec::new(),
            applied: VecDeque::new(),
            last_cmd: None,
        }
    }

    pub fn hello(&self) -> Hello {
        Hello {
            core_major: wire::CORE_MAJOR,
            core_minor: wire::CORE_MINOR,
            season: 2027,
            game_rev: 0,
            boot_id: self.boot_id,
            caps: self.caps,
        }
    }

    fn publish(&self, m: &mut DashModel, at_us: i64) {
        m.apply(Sample::Hello(self.hello()), at_us);
        m.apply(Sample::AutoOptions(self.options.clone()), at_us);
        m.apply(Sample::AutoSelected(self.selected.clone()), at_us);
    }

    fn result(&mut self, cmd: &Cmd, drive: Option<DriveState>) -> AckResult {
        if cmd.boot_id != self.boot_id {
            AckResult::WrongBootId
        } else if self.applied.contains(&cmd.nonce) {
            AckResult::NotAllowed
        } else if cmd.name != wire::AUTO_SELECT {
            AckResult::UnknownCommand
        } else if cmd.args.len() != 1 || !(cmd.args[0].is_empty() || self.options.contains(&cmd.args[0])) {
            AckResult::BadArguments
        } else if drive != Some(DriveState::Parked) {
            AckResult::NotAllowed
        } else {
            self.selected = cmd.args[0].clone();
            self.applied.push_back(cmd.nonce);
            if self.applied.len() > REMEMBERED_NONCES {
                self.applied.pop_front();
            }
            AckResult::Applied
        }
    }

    fn run(&mut self, m: &mut DashModel, at_us: i64) {
        if !self.answers {
            return;
        }
        let (due, waiting) = std::mem::take(&mut self.inbox)
            .into_iter()
            .partition(|(_, at)| at.elapsed() >= ANSWER_AFTER);
        self.inbox = waiting;
        for (value, _) in due {
            let Some(cmd) = Cmd::decode(&value) else {
                continue;
            };
            let result = self.result(&cmd, m.drive_state());
            m.apply(Sample::AutoSelected(self.selected.clone()), at_us);
            m.apply(
                Sample::Ack(Ack {
                    nonce: cmd.nonce,
                    result,
                }),
                at_us,
            );
        }
    }
}

impl CmdSink for MockRobot {
    fn send_cmd(&mut self, value: Vec<String>) -> bool {
        if self.last_cmd.as_ref() != Some(&value) {
            self.inbox.push((value.clone(), Instant::now()));
        }
        self.last_cmd = Some(value);
        true
    }
}

#[derive(Clone, Debug)]
pub struct MockData {
    pub clock: Clock,
    pub dash: DashModel,
    /// Who drives the robot and where it is, from `dash` as of the last refresh.
    pub drive: RobotView,
    pub robot: MockRobot,
    pub connection: ConnectionSettings,
    pub visual: VisualSettings,
    /// The NT client's diagnostics (Settings tab); seeded in mock mode.
    pub nt: nt::Diagnostics,
    pub demo_started: Instant,
    pub demo: bool,
    pub demo_at: Moment,
    /// The live connection (`--nt-host` / `--nt-port`): commands go to the robot through it
    /// instead of to [`MockRobot`].
    pub nt_link: Option<NtLink>,
    /// `--replay`: a recorded run in place of the robot, which takes no commands.
    pub replay: Option<ReplayState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Demo,
    PreMatch,
    Autonomous,
    AutoGap,
    Teleop,
    Fsd,
    Endgame,
    PostMatch,
    Test,
    NtDisconnected,
    NoData,
    NoContract,
    Stale,
    Disabled,
    Estop,
}

impl Scenario {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim_start_matches("hud_") {
            "demo" => Self::Demo,
            "pre_match" => Self::PreMatch,
            "autonomous" => Self::Autonomous,
            "auto_gap" => Self::AutoGap,
            "teleop" => Self::Teleop,
            "fsd" => Self::Fsd,
            "endgame" => Self::Endgame,
            "post_match" => Self::PostMatch,
            "test" => Self::Test,
            "nt_disconnected" => Self::NtDisconnected,
            "no_data" => Self::NoData,
            "no_contract" => Self::NoContract,
            "stale" => Self::Stale,
            "disabled" => Self::Disabled,
            "estop" => Self::Estop,
            _ => return None,
        })
    }
}

/// hud_base.json's pose.
pub const SEED_POSE: (f32, f32, f32) = (4.2, 2.6, 0.6);

fn seed_motion() -> DashMotion {
    let (x, y, heading) = SEED_POSE;
    DashMotion {
        x,
        y,
        heading,
        localized: true,
        ..Default::default()
    }
}

fn teleop(left: u16) -> DashClock {
    DashClock {
        period: Period::Teleop,
        running: true,
        remaining_s: left,
    }
}

impl MockData {
    pub fn new(scenario: Scenario) -> Self {
        let demo = scenario == Scenario::Demo;
        let mut data = Self {
            clock: if demo { Clock::new() } else { Clock::frozen(10_000_000) },
            dash: DashModel::new(),
            drive: RobotView::default(),
            robot: MockRobot::new(),
            connection: ConnectionSettings::default(),
            visual: VisualSettings::default(),
            nt: seed_diagnostics(),
            demo_started: Instant::now(),
            demo,
            demo_at: Moment::after(0.0),
            nt_link: None,
            replay: None,
        };
        data.apply(scenario);
        data
    }

    pub fn now_us(&self) -> i64 {
        self.clock.now_us()
    }

    pub fn put(&mut self, sample: Sample) {
        let now = self.now_us();
        self.dash.step(now);
        self.dash.apply(sample, now);
    }

    pub fn put_drive(&mut self, state: DriveState) {
        self.put(Sample::State(DashState {
            drive: Drive::Known(state),
            is_red: Some(false),
        }));
    }

    pub fn connect_robot(&mut self, up: bool) {
        let now = self.now_us();
        self.dash.step(now);
        self.dash.set_connected(up);
        if up {
            self.robot.publish(&mut self.dash, now);
        }
    }

    fn apply(&mut self, scenario: Scenario) {
        if scenario == Scenario::Demo {
            self.demo_tick();
            return;
        }
        self.dash.step(self.now_us());
        self.dash.set_connected(true);
        if scenario == Scenario::NoData {
            self.refresh_drive();
            return;
        }
        if scenario != Scenario::NoContract {
            let now = self.now_us();
            self.robot.publish(&mut self.dash, now);
        }
        let (state, clock) = match scenario {
            Scenario::PreMatch | Scenario::NoContract => (DriveState::Parked, DashClock::NONE),
            Scenario::PostMatch => (
                DriveState::Parked,
                DashClock {
                    running: false,
                    ..teleop(0)
                },
            ),
            Scenario::Autonomous => (
                DriveState::Auto,
                DashClock {
                    period: Period::Auto,
                    running: true,
                    remaining_s: 8,
                },
            ),
            Scenario::AutoGap => (
                DriveState::Hold,
                DashClock {
                    running: false,
                    ..teleop(140)
                },
            ),
            Scenario::Endgame => (DriveState::Human, teleop(22)),
            Scenario::Fsd => (DriveState::Fsd, teleop(96)),
            Scenario::Test => (DriveState::Test, DashClock::NONE),
            Scenario::Disabled => (DriveState::Fault, teleop(111)),
            Scenario::Estop => (DriveState::Estop, teleop(111)),
            _ => (DriveState::Human, teleop(111)),
        };
        self.put_drive(state);
        self.put(Sample::Clock(clock));
        self.put(Sample::Motion(seed_motion()));
        if matches!(scenario, Scenario::Teleop | Scenario::Fsd | Scenario::Autonomous) {
            let (x, y, h) = SEED_POSE;
            let path = (0..16)
                .map(|k| {
                    let d = k as f32 * 0.22;
                    [x + d * h.cos(), y + d * h.sin() + 0.02 * d * d]
                })
                .collect();
            self.put(Sample::Path(path));
        }
        match scenario {
            Scenario::NtDisconnected => {
                self.dash.set_connected(false);
                self.nt = lost_diagnostics(&self.nt);
            }
            Scenario::Stale => self.clock.advance_s(1.5),
            Scenario::NoContract => self.clock.advance_s(2.5),
            _ => {}
        }
        self.dash.step(self.now_us());
        self.refresh_drive();
    }

    /// The Settings tab's Reconnect: drops the socket and dials again now,
    /// resetting the backoff. The mock client only counts the press.
    pub fn request_reconnect(&mut self) {
        match &self.nt_link {
            Some(nt) => nt.borrow().reconnect(),
            None => self.nt.manual_reconnects += 1,
        }
    }

    pub fn nt_connected(&self) -> bool {
        self.dash.connected()
    }

    /// Steps the model to now and takes who drives from it. Returns whether that changed.
    pub fn refresh_drive(&mut self) -> bool {
        self.dash.step(self.now_us());
        let drive = self.dash.robot();
        std::mem::replace(&mut self.drive, drive) != drive
    }

    pub fn run_mock_robot(&mut self) {
        if self.nt_link.is_none() && self.replay.is_none() && self.dash.connected() {
            let now = self.now_us();
            self.dash.step(now);
            self.robot.run(&mut self.dash, now);
        }
    }

    /// Moves the demo on to now, publishing what its robot would. Returns whether who drives
    /// changed; the HUD redraws every frame regardless.
    pub fn demo_tick(&mut self) -> bool {
        if !self.demo {
            return false;
        }
        let at = Moment::after(self.demo_started.elapsed().as_secs_f64());
        let before = self.demo_at;
        self.demo_at = at;
        if !self.dash.connected() {
            self.connect_robot(true);
        }
        if at.seconds() < before.seconds() {
            self.robot.selected = "Ball Shooter Left".into();
            let now = self.now_us();
            self.robot.publish(&mut self.dash, now);
        }
        self.put(Sample::State(DashState {
            drive: Drive::Known(at.drive_state()),
            is_red: at.is_red(),
        }));
        self.put(Sample::Clock(at.clock()));
        if at.data_flows()
            && let Some(motion) = at.motion()
        {
            self.put(Sample::Motion(motion));
        }
        let ticked = (at.seconds() * 10.0).floor() != (before.seconds() * 10.0).floor();
        let driven = matches!(
            at.drive_state(),
            DriveState::Human | DriveState::Auto | DriveState::Fsd
        );
        if ticked || driven != matches!(before.drive_state(), DriveState::Human | DriveState::Auto | DriveState::Fsd) {
            let path = if driven { at.path().to_vec() } else { Vec::new() };
            self.put(Sample::Path(path));
        }
        self.run_mock_robot();
        let state = self.drive.state;
        self.refresh_drive();
        self.drive.state != state
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::{Link, PathShown};

    use super::*;

    #[test]
    fn fixtures_say_who_drives() {
        for (scenario, state, link) in [
            (Scenario::PreMatch, Some(DriveState::Parked), Link::Live),
            (Scenario::Autonomous, Some(DriveState::Auto), Link::Live),
            (Scenario::AutoGap, Some(DriveState::Hold), Link::Live),
            (Scenario::Teleop, Some(DriveState::Human), Link::Live),
            (Scenario::Fsd, Some(DriveState::Fsd), Link::Live),
            (Scenario::Test, Some(DriveState::Test), Link::Live),
            (Scenario::Disabled, Some(DriveState::Fault), Link::Live),
            (Scenario::Estop, Some(DriveState::Estop), Link::Live),
            (Scenario::NtDisconnected, Some(DriveState::Human), Link::NoLink),
            (Scenario::Stale, Some(DriveState::Human), Link::Stale),
            (Scenario::PostMatch, Some(DriveState::Parked), Link::Live),
            (Scenario::NoData, None, Link::NoData),
            (Scenario::NoContract, None, Link::NoData),
        ] {
            let data = MockData::new(scenario);
            assert_eq!(data.drive.state, state, "{scenario:?}");
            assert_eq!(data.dash.link(), link, "{scenario:?}");
            assert_eq!(data.drive.pose_is_live, link == Link::Live, "{scenario:?}");
        }
        assert!(matches!(MockData::new(Scenario::Teleop).dash.path_shown(), PathShown::Rolling(_)));
        assert!(!MockData::new(Scenario::NoContract).dash.notices().is_empty());
    }

    #[test]
    fn the_demo_tells_whenever_who_drives_changes_through_the_same_model() {
        let mut data = MockData::new(Scenario::Demo);
        let start = Instant::now();
        let mut changes = 0;
        let mut stale = false;
        let mut grey = false;
        for i in 0..(crate::demo::LAP_S / 0.02) as u32 {
            data.demo_started = start - Duration::from_secs_f64(f64::from(i) * 0.02);
            data.clock = Clock::frozen(i64::from(i) * 20_000);
            let before = data.drive.state;
            let told = data.demo_tick();
            if data.drive.state != before {
                changes += 1;
                assert!(told, "{before:?} to {:?} unannounced", data.drive.state);
            }
            stale |= data.dash.link() == Link::Stale;
            grey |= data.drive.state == Some(DriveState::Human)
                && matches!(data.dash.path_shown(), PathShown::Rolling(_));
        }
        assert!(changes >= 8, "{changes}");
        assert!(stale, "the data drops out once a lap");
        assert!(grey, "the planner's proposal shows while a person drives");
    }

    #[test]
    fn the_mock_robot_answers_like_the_robot() {
        let mut data = MockData::new(Scenario::PreMatch);
        let boot = data.robot.boot_id.to_string();
        let send = |d: &mut MockData, nonce: &str, arg: &str| {
            d.robot.send_cmd(vec![boot.clone(), nonce.into(), "auto.select".into(), arg.into()])
        };
        send(&mut data, "5", "Stay And Shoot");
        send(&mut data, "5", "Stay And Shoot");
        send(&mut data, "6", "Nope");
        std::thread::sleep(ANSWER_AFTER);
        data.run_mock_robot();
        let acks: Vec<(i64, AckResult)> = data.dash.acks().map(|a| (a.nonce, a.result)).collect();
        assert_eq!(acks, [(5, AckResult::Applied), (6, AckResult::BadArguments)], "the repeat never arrived");
        assert_eq!(data.dash.auto_selected(), Some("Stay And Shoot"));
    }
}
