//! The values the screens show: the `/dash` model, filled by `nt_source` from a robot, by `replay`
//! from a recorded run, or frozen for a fixture, plus the settings. Screens only read these fields and write the
//! user-facing settings back.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dash_core::dash::command::CmdSink;
use dash_core::dash::wire::{
    self, Ack, AckResult, CAP_FSD, CAP_FSD_CANCEL, CAP_FSD_CMD, CAP_FSD_ENGAGE, CAP_FUEL, Cmd,
    DashClock, DashFsd, DashFuel, DashMotion, DashState, Drive, EndReason, FUEL_CELL_M, FUEL_CELLS, FUEL_COLS,
    FUEL_PER_BALL, FUEL_ROWS, FsdStatus, FuelSource, Hello, Period,
};
use dash_core::dash::{Clock, DashModel, DriveState, Link, RobotView, Sample};
use dash_core::nt;
pub use dash_core::settings::{ConnectionSettings, VisualSettings};

use crate::nt_source::NtLink;
use crate::replay::ReplayState;

/// Longer than every wait in `dash_core::dash`, the longest being `HELLO_WAIT_US`.
const SETTLED_AFTER: Duration = Duration::from_secs(3);
const ANSWER_AFTER: Duration = Duration::from_millis(250);
const REMEMBERED_NONCES: usize = 16;
const FUEL_EVERY: Duration = Duration::from_millis(200);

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answers {
    Robot,
    Nothing,
    /// This ack code to every command.
    Always(i64),
}

/// The robot behind the fixtures: its hello, its autos, and the robot PR's
/// `DashCommandHandler` rules for `/dash/cmd`, including that NT drops a value equal to the last.
#[derive(Clone, Debug)]
pub struct MockRobot {
    pub boot_id: i64,
    pub caps: i64,
    pub options: Vec<String>,
    pub selected: String,
    pub answers: Answers,
    /// Each with its NT timestamp and when it arrived.
    inbox: Vec<(Vec<String>, i64, Instant)>,
    seen: VecDeque<i64>,
    fsd: DashFsd,
    fsd_since_us: i64,
    reports: i64,
    pub last_cmd: Option<Vec<String>>,
}

impl MockRobot {
    fn new() -> Self {
        Self {
            boot_id: 123_456_789,
            caps: CAP_FSD | CAP_FSD_CMD | CAP_FSD_ENGAGE | CAP_FSD_CANCEL,
            options: base_autos(),
            selected: "Ball Shooter Left".into(),
            answers: Answers::Robot,
            inbox: Vec::new(),
            seen: VecDeque::new(),
            fsd: DashFsd::START,
            fsd_since_us: 0,
            reports: 0,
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

    /// `/dash/state` with the `/dash/fsd` value that belongs to it, at one timestamp of their own.
    fn report_drive(&mut self, m: &mut DashModel, state: DashState, at_us: i64) {
        self.reports += 1;
        let stamp = at_us + self.reports;
        let was_fsd = self.fsd.status == FsdStatus::Driving;
        if !was_fsd {
            self.fsd_since_us = nt::Clock::real().now_us();
        }
        self.fsd = match state.drive {
            Drive::Known(DriveState::Fsd) => DashFsd { status: FsdStatus::Driving, ..DashFsd::START },
            Drive::Known(DriveState::Human) if was_fsd => {
                DashFsd { ended: EndReason::DriverTakeover, ..DashFsd::START }
            }
            _ if was_fsd => DashFsd { ended: EndReason::Disabled, ..DashFsd::START },
            _ => self.fsd,
        };
        m.apply_at(Sample::State(state), at_us, stamp);
        if m.caps().fsd_cmd {
            m.apply_at(Sample::Fsd(self.fsd), at_us, stamp);
        }
    }

    fn result(&mut self, cmd: &Cmd, sent_us: i64, m: &mut DashModel, at_us: i64) -> AckResult {
        if cmd.boot_id != self.boot_id {
            return AckResult::WrongBootId;
        }
        if self.seen.contains(&cmd.nonce) {
            return AckResult::NotAllowed;
        }
        self.seen.push_back(cmd.nonce);
        if self.seen.len() > REMEMBERED_NONCES {
            self.seen.pop_front();
        }
        match cmd.name.as_str() {
            wire::AUTO_SELECT => self.select(&cmd.args, m.drive_state()),
            wire::FSD_ENGAGE if self.hello().caps().fsd_engage => self.engage(&cmd.args, m, at_us),
            wire::FSD_CANCEL if self.hello().caps().fsd_cancel => self.cancel(&cmd.args, sent_us, m, at_us),
            _ => AckResult::UnknownCommand,
        }
    }

    fn select(&mut self, args: &[String], drive: Option<DriveState>) -> AckResult {
        match args {
            [auto] if auto.is_empty() || self.options.contains(auto) => {
                if drive != Some(DriveState::Parked) {
                    return AckResult::NotAllowed;
                }
                self.selected = auto.clone();
                AckResult::Applied
            }
            _ => AckResult::BadArguments,
        }
    }

    fn engage(&mut self, args: &[String], m: &mut DashModel, at_us: i64) -> AckResult {
        if !args.is_empty() {
            return AckResult::BadArguments;
        }
        match m.drive_state() {
            Some(DriveState::Fsd) => AckResult::Applied,
            Some(DriveState::Human) => {
                let is_red = m.robot().is_red;
                self.report_drive(m, DashState { drive: Drive::Known(DriveState::Fsd), is_red }, at_us);
                AckResult::Applied
            }
            _ => AckResult::NotAllowed,
        }
    }

    fn cancel(&mut self, args: &[String], sent_us: i64, m: &mut DashModel, at_us: i64) -> AckResult {
        if !args.is_empty() {
            return AckResult::BadArguments;
        }
        if m.drive_state() == Some(DriveState::Fsd) {
            if sent_us < self.fsd_since_us {
                return AckResult::NotAllowed;
            }
            let is_red = m.robot().is_red;
            self.report_drive(m, DashState { drive: Drive::Known(DriveState::Human), is_red }, at_us);
        }
        AckResult::Applied
    }

    fn run(&mut self, m: &mut DashModel, at_us: i64) {
        if self.answers == Answers::Nothing {
            return;
        }
        let (due, waiting) = std::mem::take(&mut self.inbox)
            .into_iter()
            .partition(|(_, _, at)| at.elapsed() >= ANSWER_AFTER);
        self.inbox = waiting;
        for (value, sent_us, _) in due {
            let Some(cmd) = Cmd::decode(&value) else {
                continue;
            };
            let result = match self.answers {
                Answers::Always(code) => AckResult::from_wire(code),
                _ => self.result(&cmd, sent_us, m, at_us),
            };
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
    fn send_cmd(&mut self, value: Vec<String>, _: Option<Instant>) -> bool {
        self.send_cmd_as_of(value, i64::MAX)
    }

    fn send_cmd_as_of(&mut self, value: Vec<String>, stamp_us: i64) -> bool {
        if self.last_cmd.as_ref() != Some(&value) {
            self.inbox.push((value.clone(), stamp_us, Instant::now()));
        }
        self.last_cmd = Some(value);
        true
    }
}

/// Invented balls and an invented camera at [`SEED_POSE`] that turns to look all around, for the
/// fixtures only.
#[derive(Clone, Debug)]
struct MockFuel {
    t: f32,
    sent: Instant,
    estimate: Vec<f32>,
    age_s: Vec<f32>,
}

impl MockFuel {
    const LAP_S: f32 = 9.0;
    const HALF_VIEW: f32 = 0.6;
    const RANGE_M: f32 = 7.5;
    const FADE_S: f32 = 3.0;

    fn new() -> Self {
        let mut fuel = Self {
            t: 0.0,
            sent: Instant::now(),
            estimate: vec![0.0; FUEL_CELLS],
            age_s: vec![f32::INFINITY; FUEL_CELLS],
        };
        for _ in 0..51 {
            fuel.look();
        }
        fuel
    }

    fn balls(t: f32) -> impl Iterator<Item = [f32; 2]> {
        let heap = |n: usize, radius: f32, x: f32, y: f32| {
            (0..n).map(move |i| {
                let r = radius * (i as f32 / n as f32).powf(0.75);
                let (sin, cos) = (i as f32 * 2.4).sin_cos();
                [x + r * cos, y + r * sin]
            })
        };
        let loose = (0..40).map(move |i| {
            let i = i as f32;
            let (x, y) = ((i * 0.618).fract() * 16.0 + 0.2, (i * 0.755).fract() * 7.6 + 0.2);
            [x + 0.3 * (0.4 * t + i).sin(), y + 0.3 * (0.3 * t + 2.0 * i).cos()]
        });
        heap(160, 1.4, 8.3 + 0.8 * (0.25 * t).sin(), 4.0 + 1.2 * (0.2 * t).cos())
            .chain(heap(35, 0.7, 2.0, 6.2 + 0.5 * (0.3 * t).sin()))
            .chain(loose)
    }

    fn look(&mut self) {
        let dt = FUEL_EVERY.as_secs_f32();
        self.t += dt;
        let cell_m = FUEL_CELL_M as f32;
        let mut there = vec![0.0; FUEL_CELLS];
        for [x, y] in Self::balls(self.t) {
            let (x, y) = (x / cell_m - 0.5, y / cell_m - 0.5);
            let (col, row) = (x.floor(), y.floor());
            for (c, along) in [(col, 1.0 - (x - col)), (col + 1.0, x - col)] {
                for (r, across) in [(row, 1.0 - (y - row)), (row + 1.0, y - row)] {
                    if (0.0..FUEL_COLS as f32).contains(&c) && (0.0..FUEL_ROWS as f32).contains(&r) {
                        there[r as usize * FUEL_COLS + c as usize] += along * across;
                    }
                }
            }
        }
        let (us_x, us_y, _) = SEED_POSE;
        let facing = self.t * TAU / Self::LAP_S;
        for (i, there) in there.into_iter().enumerate() {
            let dx = ((i % FUEL_COLS) as f32 + 0.5) * cell_m - us_x;
            let dy = ((i / FUEL_COLS) as f32 + 0.5) * cell_m - us_y;
            let off = (dy.atan2(dx) - facing + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
            if off.abs() < Self::HALF_VIEW && dx.hypot(dy) < Self::RANGE_M {
                (self.estimate[i], self.age_s[i]) = (there, 0.0);
            } else {
                self.age_s[i] += dt;
            }
        }
    }

    fn map(&self) -> DashFuel {
        let mut map = DashFuel::unseen(FuelSource::SimulatedCameras);
        for (i, (balls, age_s)) in self.estimate.iter().zip(&self.age_s).enumerate() {
            let fade = (-age_s / Self::FADE_S).exp();
            map.balls_20th[i] = (balls * fade * FUEL_PER_BALL).round() as u8;
            map.conf[i] = (255.0 * fade).round() as u8;
        }
        map
    }
}

#[derive(Clone, Debug)]
pub struct MockData {
    pub clock: Clock,
    pub dash: DashModel,
    /// Who drives the robot and where it is, from `dash` as of the last refresh.
    pub drive: RobotView,
    link: Link,
    has_fuel: bool,
    pub robot: MockRobot,
    fuel: Option<MockFuel>,
    pub connection: ConnectionSettings,
    pub visual: VisualSettings,
    /// The NT client's diagnostics (Settings tab); seeded in mock mode.
    pub nt: nt::Diagnostics,
    /// The live connection (`--nt-host` / `--nt-port`): commands go to the robot through it
    /// instead of to [`MockRobot`].
    pub nt_link: Option<NtLink>,
    /// When the robot last sent something or was sent a command. See [`Self::settled`].
    pub stirred: Instant,
    /// `--replay`: a recorded run in place of the robot, which takes no commands.
    pub replay: Option<ReplayState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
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
        let mut data = Self {
            clock: Clock::frozen(10_000_000),
            dash: DashModel::new(),
            drive: RobotView::default(),
            link: Link::NoLink,
            has_fuel: false,
            robot: MockRobot::new(),
            fuel: None,
            connection: ConnectionSettings::default(),
            visual: VisualSettings::default(),
            nt: seed_diagnostics(),
            nt_link: None,
            stirred: Instant::now(),
            replay: None,
        };
        data.apply(scenario);
        data
    }

    pub fn now_us(&self) -> i64 {
        self.clock.now_us()
    }

    /// The robot's clock at `at`, on which its values and commands are stamped.
    pub fn robot_us_at(&self, at: Instant) -> Option<i64> {
        match &self.nt_link {
            Some(nt) => nt.borrow().server_us_at(at),
            None => Some(nt::Clock::real().us_at(at)),
        }
    }

    /// Nothing about the live robot changes by the passing of time alone until it is heard from
    /// again: every wait, fade and timeout of the model and of the commands has run out.
    pub fn settled(&self) -> bool {
        self.nt_link.is_some()
            && self.stirred.elapsed() >= SETTLED_AFTER
            && !self.dash.counting_down()
    }

    pub fn put(&mut self, sample: Sample) {
        let now = self.now_us();
        self.dash.step(now);
        self.dash.apply(sample, now);
    }

    pub fn put_drive(&mut self, state: DriveState) {
        let now = self.now_us();
        self.dash.step(now);
        let is_red = self.dash.robot().is_red.or(Some(false));
        self.robot.report_drive(&mut self.dash, DashState { drive: Drive::Known(state), is_red }, now);
    }

    pub fn put_alliance(&mut self, is_red: Option<bool>) {
        let now = self.now_us();
        self.dash.step(now);
        let drive = Drive::Known(self.dash.robot().state.unwrap_or(DriveState::Parked));
        self.robot.report_drive(&mut self.dash, DashState { drive, is_red }, now);
    }

    pub fn connect_robot(&mut self, up: bool) {
        let now = self.now_us();
        self.dash.step(now);
        self.dash.set_connected(up);
        if up {
            self.robot.publish(&mut self.dash, now);
        }
    }

    /// Drops the fixture's link, or restores it with the robot a person drives.
    pub fn relink(&mut self, up: bool) {
        self.connect_robot(up);
        if up {
            self.put_drive(DriveState::Human);
            self.put(Sample::Motion(seed_motion()));
        }
    }

    fn apply(&mut self, scenario: Scenario) {
        self.dash.step(self.now_us());
        self.dash.set_connected(true);
        if scenario == Scenario::NoData {
            self.refresh_drive();
            return;
        }
        if matches!(scenario, Scenario::Teleop | Scenario::Fsd) {
            self.robot.caps |= CAP_FUEL;
            self.fuel = Some(MockFuel::new());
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
        if let Some(map) = self.fuel.as_ref().map(MockFuel::map) {
            self.put(Sample::Fuel(Arc::new(map)));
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

    /// Steps the model to now and takes who drives from it. Returns whether that, the
    /// link or whether there is a ball map changed.
    pub fn refresh_drive(&mut self) -> bool {
        self.dash.step(self.now_us());
        let now = (self.dash.robot(), self.dash.link(), self.dash.fuel().is_some());
        let before = (self.drive, self.link, self.has_fuel);
        (self.drive, self.link, self.has_fuel) = now;
        now != before
    }

    /// Returns whether it sent a new ball map.
    pub fn run_mock_robot(&mut self) -> bool {
        if self.nt_link.is_some() || self.replay.is_some() || !self.dash.connected() {
            return false;
        }
        let now = self.now_us();
        self.dash.step(now);
        self.robot.run(&mut self.dash, now);
        let Some(fuel) = self.fuel.as_mut().filter(|f| f.sent.elapsed() >= FUEL_EVERY) else {
            return false;
        };
        fuel.sent = Instant::now();
        fuel.look();
        let map = Arc::new(fuel.map());
        self.dash.apply(Sample::Fuel(map), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::PathShown;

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
    fn the_teleop_fixture_has_a_ball_map_that_moves() {
        let mut data = MockData::new(Scenario::Teleop);
        let first = data.dash.fuel().unwrap().clone();
        let count = |f: &dyn Fn(u8, u8) -> bool| {
            first.balls_20th.iter().zip(&first.conf).filter(|&(&b, &c)| f(b, c)).count()
        };
        assert!(count(&|b, _| b >= 30) > 10, "dense");
        assert!(count(&|b, _| (1..20).contains(&b)) > 30, "sparse");
        assert!(count(&|b, c| b > 0 && c < 200) > 30, "fading");
        assert!(count(&|_, c| c == 0) > 300, "never seen");
        assert!(count(&|b, c| b == 0 && c == 255) > 30, "seen empty");
        let mut sent = |at: Instant| {
            data.fuel.as_mut().unwrap().sent = at;
            data.run_mock_robot()
        };
        assert!(!sent(Instant::now() + Duration::from_secs(60)), "not before its time");
        assert!(sent(Instant::now().checked_sub(FUEL_EVERY).unwrap()));
        assert_ne!(**data.dash.fuel().unwrap(), *first);
        data.relink(false);
        assert!(data.dash.fuel().is_none());
        assert!(MockData::new(Scenario::NoData).dash.fuel().is_none());
    }

    #[test]
    fn the_mock_robot_answers_like_the_robot() {
        let mut data = MockData::new(Scenario::PreMatch);
        let boot = data.robot.boot_id.to_string();
        let send = |d: &mut MockData, nonce: &str, arg: &str| {
            d.robot.send_cmd(vec![boot.clone(), nonce.into(), "auto.select".into(), arg.into()], None)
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
