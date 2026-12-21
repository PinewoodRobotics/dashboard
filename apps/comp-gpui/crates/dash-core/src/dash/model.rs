//! The dashboard's model of the robot, fed decoded `/dash` values and the NT connection state, and
//! asked once per frame what to show. No NT access and no clock of its own, so it runs the same
//! from a robot, from the demo and under a frozen clock in tests.

use std::collections::{BTreeSet, VecDeque};

use super::wire::{
    self, Ack, DashClock, DashMotion, DashState, Drive, DriveState, Hello, Period, StructTopic,
};
use crate::autos::Pose;
use crate::nt::NtValue;

pub const STALE_AFTER_US: i64 = 500_000;
pub const HELLO_WAIT_US: i64 = 2_000_000;
pub const PATH_MAX_AGE_US: i64 = 500_000;
pub const EXTRAPOLATE_MAX_US: i64 = 100_000;
const CLOCK_TICK_US: i64 = 1_000_000;
/// How late after its timestamp a tick may arrive before the live timer holds. NT delivers values
/// up to about 100 ms after they are set, so a cap of exactly one tick would hold every second.
const CLOCK_LATE_US: i64 = 250_000;
const CLOCK_BLEND_US: i64 = 250_000;
const CLOCK_BLEND_MAX_S: f64 = 0.2;
const ACK_HISTORY: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    Hello(Hello),
    State(DashState),
    Clock(DashClock),
    Motion(DashMotion),
    Path(Vec<[f32; 2]>),
    AutoOptions(Vec<String>),
    AutoSelected(String),
    Ack(Ack),
}

impl Sample {
    fn slot(&self) -> usize {
        match self {
            Sample::Hello(_) => 0,
            Sample::State(_) => 1,
            Sample::Clock(_) => 2,
            Sample::Motion(_) => 3,
            Sample::Path(_) => 4,
            Sample::AutoOptions(_) => 5,
            Sample::AutoSelected(_) => 6,
            Sample::Ack(_) => 7,
        }
    }
}

/// The dashboard's own link conditions (section 4.2). They are never sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    NoLink,
    /// Connected, but no contract or no motion on this connection yet.
    NoData,
    Live,
    Stale,
}

impl Link {
    pub fn text(self) -> &'static str {
        match self {
            Link::Live => "",
            Link::NoLink => "NT Disconnected",
            Link::NoData => "No Robot Data",
            Link::Stale => "Robot Data Stale",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timed<T> {
    pub value: T,
    pub at_us: i64,
}

/// Who drives and where the robot is, for the 3D view and the warnings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RobotView {
    /// `None` until a drive state arrives. Link loss holds it.
    pub state: Option<DriveState>,
    /// Blue-origin metres and radians, advanced by velocity to now.
    pub pose: Option<Pose>,
    pub pose_is_live: bool,
    pub is_red: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockView {
    pub period: Period,
    pub left_s: f64,
    pub running: bool,
    /// The link is not live and the time runs on from the last tick without the robot.
    pub estimated: bool,
}

/// How far the shown time was from a new tick's when it arrived, eased out over `CLOCK_BLEND_US`.
#[derive(Clone, Copy, Debug)]
struct ClockBlend {
    from_us: i64,
    offset_s: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PathShown {
    Nothing,
    Rolling(Vec<[f32; 2]>),
    /// AUTO with no `/dash/path` on this connection: cut the selected auto's route instead.
    AutoAhead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    NoContract,
    WrongMajor(i64),
    DriveUnset,
    DriveUnknown(u8),
    FsdWithoutCapability,
    Fault(String),
}

impl Notice {
    pub fn text(&self) -> String {
        match self {
            Notice::NoContract => "Robot has no dashboard contract".into(),
            Notice::WrongMajor(n) => {
                format!("Robot speaks dash {n}, this dashboard speaks {}", wire::CORE_MAJOR)
            }
            Notice::DriveUnset => "Contract fault: drive state 0".into(),
            Notice::DriveUnknown(n) => format!("Unknown drive state {n}"),
            Notice::FsdWithoutCapability => "Contract fault: FSD without the FSD capability".into(),
            Notice::Fault(topic) => format!("Contract fault: {topic}"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DashModel {
    now_us: i64,
    connected: bool,
    connected_at_us: i64,
    hello: Option<Hello>,
    hello_fresh: bool,
    held: Vec<(Sample, i64)>,
    drive: Option<Drive>,
    state: Option<DriveState>,
    is_red: Option<bool>,
    clock: Option<Timed<DashClock>>,
    clock_blend: Option<ClockBlend>,
    motion: Option<Timed<DashMotion>>,
    motion_arrived_us: Option<i64>,
    path: Option<Timed<Vec<[f32; 2]>>>,
    auto_options: Option<Vec<String>>,
    auto_options_fresh: bool,
    auto_selected: Option<String>,
    auto_selected_fresh: bool,
    acks: VecDeque<Ack>,
    faults: BTreeSet<String>,
    bad_schemas: BTreeSet<&'static str>,
    restarts: u32,
}

impl DashModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn now_us(&self) -> i64 {
        self.now_us
    }

    pub fn step(&mut self, now_us: i64) {
        self.now_us = now_us;
    }

    /// Values from an earlier connection are kept, to hold the view, but no longer count as live.
    pub fn set_connected(&mut self, connected: bool) {
        if connected == self.connected {
            return;
        }
        self.connected = connected;
        self.connected_at_us = self.now_us;
        self.hello_fresh = false;
        self.held.clear();
        self.motion_arrived_us = None;
        self.auto_options_fresh = false;
        self.auto_selected_fresh = false;
        self.path = None;
        if connected {
            self.faults.clear();
            self.bad_schemas.clear();
        }
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    /// One NT value of a `/dash` topic or a `/.schema/struct:Dash*` topic. `at_us` is the value's
    /// NT timestamp on the dashboard's clock.
    pub fn ingest(&mut self, topic: &str, type_str: &str, value: &NtValue, at_us: i64) {
        if let Some(name) = topic.strip_prefix("/.schema/struct:") {
            self.check_schema(name, value);
            return;
        }
        let Some(sample) = self.decode(topic, type_str, value) else {
            return;
        };
        self.apply(sample, at_us);
    }

    fn check_schema(&mut self, name: &str, value: &NtValue) {
        let Some(s) = wire::STRUCTS.iter().find(|s| s.name == name) else {
            return;
        };
        let text = match value {
            NtValue::Raw(b) => String::from_utf8_lossy(b).into_owned(),
            NtValue::String(s) => s.clone(),
            _ => return,
        };
        if !wire::same_schema(&text, s.schema) {
            self.bad_schemas.insert(s.topic);
            self.faults.insert(s.topic.to_owned());
        }
    }

    fn fault(&mut self, topic: &str) -> Option<Sample> {
        self.faults.insert(topic.to_owned());
        None
    }

    fn decode(&mut self, topic: &str, type_str: &str, value: &NtValue) -> Option<Sample> {
        if let Some(s) = wire::struct_topic(topic) {
            return self.decode_struct(s, type_str, value);
        }
        let sample = match (topic, value) {
            (wire::HELLO, NtValue::IntArray(v)) if type_str == "int[]" => Hello::decode(v).map(Sample::Hello),
            (wire::AUTO_OPTIONS, NtValue::StringArray(v)) => Some(Sample::AutoOptions(v.clone())),
            (wire::AUTO_SELECTED, NtValue::String(s)) if type_str == "string" => {
                Some(Sample::AutoSelected(s.clone()))
            }
            (wire::ACK, NtValue::IntArray(v)) if type_str == "int[]" => Ack::decode(v).map(Sample::Ack),
            (wire::HELLO | wire::AUTO_OPTIONS | wire::AUTO_SELECTED | wire::ACK, _) => None,
            _ => return None,
        };
        sample.or_else(|| self.fault(topic))
    }

    fn decode_struct(&mut self, s: &StructTopic, type_str: &str, value: &NtValue) -> Option<Sample> {
        if self.bad_schemas.contains(s.topic) {
            return None;
        }
        let NtValue::Raw(b) = value else {
            return self.fault(s.topic);
        };
        if type_str != s.type_str {
            return self.fault(s.topic);
        }
        let sample = match s.topic {
            wire::STATE => DashState::decode(b).map(Sample::State),
            wire::CLOCK => DashClock::decode(b).map(Sample::Clock),
            wire::MOTION => DashMotion::decode(b).map(Sample::Motion),
            _ => wire::decode_path(b).map(Sample::Path),
        };
        sample.or_else(|| self.fault(s.topic))
    }

    /// Values before this connection's hello wait for it, so that nothing is read from a robot
    /// that turns out to speak another major.
    pub fn apply(&mut self, sample: Sample, at_us: i64) {
        if !self.connected {
            return;
        }
        if let Sample::Hello(hello) = sample {
            self.take_hello(hello);
            return;
        }
        if !self.hello_fresh {
            let slot = sample.slot();
            if !matches!(sample, Sample::Ack(_)) {
                self.held.retain(|(s, _)| s.slot() != slot);
            }
            self.held.push((sample, at_us));
            return;
        }
        if !self.compatible() {
            return;
        }
        match sample {
            Sample::Hello(_) => {}
            Sample::State(s) => {
                self.drive = Some(s.drive);
                if let Drive::Known(state) = s.drive {
                    self.state = Some(state);
                }
                self.is_red = s.is_red;
            }
            Sample::Clock(c) => self.take_clock(c, at_us),
            Sample::Motion(m) => {
                self.motion = Some(Timed { value: m, at_us });
                self.motion_arrived_us = Some(self.now_us);
            }
            Sample::Path(p) => self.path = Some(Timed { value: p, at_us }),
            Sample::AutoOptions(o) => {
                self.auto_options = Some(o);
                self.auto_options_fresh = true;
            }
            Sample::AutoSelected(s) => {
                self.auto_selected = Some(s);
                self.auto_selected_fresh = true;
            }
            Sample::Ack(a) => {
                self.acks.push_back(a);
                if self.acks.len() > ACK_HISTORY {
                    self.acks.pop_front();
                }
            }
        }
    }

    fn take_clock(&mut self, clock: DashClock, at_us: i64) {
        let before = self.clock_view();
        self.clock = Some(Timed { value: clock, at_us });
        self.clock_blend = None;
        let (Some(b), Some(a)) = (before, self.clock_view()) else {
            return;
        };
        let offset_s = b.left_s - a.left_s;
        let smooth = b.running && a.running && !b.estimated && !a.estimated && b.period == a.period;
        if smooth && offset_s.abs() <= CLOCK_BLEND_MAX_S {
            self.clock_blend = Some(ClockBlend {
                from_us: self.now_us,
                offset_s,
            });
        }
    }

    fn take_hello(&mut self, hello: Hello) {
        let restarted = self.hello.is_some_and(|h| h.boot_id != hello.boot_id);
        if restarted {
            self.restarts += 1;
            self.motion = None;
            self.motion_arrived_us = None;
            self.path = None;
            self.clock = None;
        }
        self.hello = Some(hello);
        self.hello_fresh = true;
        for (sample, at_us) in std::mem::take(&mut self.held) {
            self.apply(sample, at_us);
        }
    }

    fn compatible(&self) -> bool {
        self.hello.is_some_and(|h| h.core_major == wire::CORE_MAJOR)
    }

    /// The robot's hello on this connection, when it speaks this dashboard's major.
    pub fn hello(&self) -> Option<&Hello> {
        self.hello.as_ref().filter(|_| self.hello_fresh && self.compatible())
    }

    pub fn boot_id(&self) -> Option<i64> {
        self.hello.map(|h| h.boot_id)
    }

    /// How many times `boot_id` has changed: the robot program restarted.
    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    pub fn has_fsd(&self) -> bool {
        self.hello.is_some_and(|h| h.has_fsd())
    }

    pub fn link(&self) -> Link {
        if !self.connected {
            return Link::NoLink;
        }
        match self.motion_arrived_us {
            _ if self.hello().is_none() => Link::NoData,
            None => Link::NoData,
            Some(t) if self.now_us - t >= STALE_AFTER_US => Link::Stale,
            Some(_) => Link::Live,
        }
    }

    pub fn is_live(&self) -> bool {
        self.link() == Link::Live
    }

    /// The last drive state, held through link loss and never timed out.
    pub fn drive_state(&self) -> Option<DriveState> {
        self.state
    }

    pub fn robot(&self) -> RobotView {
        let live = self.is_live();
        let pose = self.motion.as_ref().map(|m| {
            let dt = (self.now_us - m.at_us).clamp(0, EXTRAPOLATE_MAX_US) as f64 / 1e6;
            let dt = if live { dt } else { 0.0 };
            let v = &m.value;
            Pose::new(
                f64::from(v.x) + f64::from(v.vx) * dt,
                f64::from(v.y) + f64::from(v.vy) * dt,
                f64::from(v.heading) + f64::from(v.omega) * dt,
            )
        });
        RobotView {
            state: self.state,
            pose,
            pose_is_live: live && self.motion.as_ref().is_some_and(|m| m.value.localized),
            is_red: self.is_red,
        }
    }

    pub fn motion(&self) -> Option<&Timed<DashMotion>> {
        self.motion.as_ref()
    }

    pub fn clock(&self) -> Option<&Timed<DashClock>> {
        self.clock.as_ref()
    }

    /// `None` without a clock. While live the time is smooth between the 1 Hz ticks, eases into each
    /// new one and never runs more than a tick and `CLOCK_LATE_US` ahead of the last one; without
    /// the link it runs on as an estimate.
    pub fn clock_view(&self) -> Option<ClockView> {
        let c = self.clock.as_ref().filter(|c| c.value.has_clock())?;
        let remaining = f64::from(c.value.remaining_s);
        let elapsed = (self.now_us - c.at_us).max(0);
        let estimated = c.value.running && !self.is_live() && elapsed > CLOCK_TICK_US;
        let left = if !c.value.running {
            remaining
        } else if estimated {
            remaining - elapsed as f64 / 1e6
        } else {
            let blend = self.clock_blend.map_or(0.0, |b| {
                let left = 1.0 - (self.now_us - b.from_us).max(0) as f64 / CLOCK_BLEND_US as f64;
                b.offset_s * left.max(0.0)
            });
            remaining - elapsed.min(CLOCK_TICK_US + CLOCK_LATE_US) as f64 / 1e6 + blend
        };
        Some(ClockView {
            period: c.value.period,
            left_s: left.max(0.0),
            running: c.value.running,
            estimated,
        })
    }

    pub fn path(&self) -> Option<&Timed<Vec<[f32; 2]>>> {
        self.path.as_ref()
    }

    /// Blue under AUTO and FSD, grey under HUMAN from a robot that declares FSD, else nothing.
    /// The renderer colours it from the drive mode it is sent.
    pub fn path_shown(&self) -> PathShown {
        if !self.is_live() {
            return PathShown::Nothing;
        }
        let rolling = || match &self.path {
            Some(p) if self.now_us - p.at_us <= PATH_MAX_AGE_US && p.value.len() >= 2 => {
                PathShown::Rolling(p.value.clone())
            }
            _ => PathShown::Nothing,
        };
        match self.state {
            Some(DriveState::Auto) if self.path.is_none() => PathShown::AutoAhead,
            Some(DriveState::Auto | DriveState::Fsd) => rolling(),
            Some(DriveState::Human) if self.has_fsd() => rolling(),
            _ => PathShown::Nothing,
        }
    }

    pub fn auto_options(&self) -> Option<&[String]> {
        self.auto_options.as_deref()
    }

    pub fn auto_selected(&self) -> Option<&str> {
        self.auto_selected.as_deref()
    }

    /// The robot offers auto selection on this connection.
    pub fn auto_live(&self) -> bool {
        self.connected && self.hello().is_some() && self.auto_options_fresh
    }

    pub fn auto_selected_live(&self) -> bool {
        self.connected && self.hello().is_some() && self.auto_selected_fresh
    }

    pub fn acks(&self) -> impl Iterator<Item = &Ack> {
        self.acks.iter()
    }

    pub fn faults(&self) -> impl Iterator<Item = &str> {
        self.faults.iter().map(String::as_str)
    }

    pub fn notices(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        if self.connected {
            match self.hello.filter(|_| self.hello_fresh) {
                Some(h) if h.core_major != wire::CORE_MAJOR => out.push(Notice::WrongMajor(h.core_major)),
                None if self.now_us - self.connected_at_us >= HELLO_WAIT_US => out.push(Notice::NoContract),
                _ => {}
            }
        }
        match self.drive {
            Some(Drive::Unset) => out.push(Notice::DriveUnset),
            Some(Drive::Unknown(n)) => out.push(Notice::DriveUnknown(n)),
            Some(Drive::Known(DriveState::Fsd)) if !self.has_fsd() => out.push(Notice::FsdWithoutCapability),
            _ => {}
        }
        out.extend(self.faults.iter().map(|t| Notice::Fault(t.clone())));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::wire::{AckResult, CAP_FSD};

    const MS: i64 = 1_000;

    fn hello(boot_id: i64, caps: i64) -> NtValue {
        NtValue::IntArray(vec![1, 0, 2027, 0, boot_id, caps])
    }

    fn state(drive: u8, alliance: u8) -> NtValue {
        NtValue::Raw(vec![drive, alliance])
    }

    fn motion(x: f32, vx: f32, localized: bool) -> NtValue {
        NtValue::Raw(
            DashMotion {
                x,
                y: 1.0,
                vx,
                localized,
                ..Default::default()
            }
            .encode(),
        )
    }

    struct Robot {
        m: DashModel,
        now: i64,
    }

    impl Robot {
        fn connected(caps: i64) -> Self {
            let mut r = Self {
                m: DashModel::new(),
                now: 1_000_000,
            };
            r.m.step(r.now);
            r.m.set_connected(true);
            r.put(wire::HELLO, "int[]", hello(7, caps));
            r
        }

        fn put(&mut self, topic: &str, type_str: &str, v: NtValue) {
            self.m.ingest(topic, type_str, &v, self.now);
        }

        fn drive(&mut self, drive: u8) {
            self.put(wire::STATE, "struct:DashState", state(drive, 1));
        }

        fn motion(&mut self) {
            self.put(wire::MOTION, "struct:DashMotion", motion(2.0, 1.0, true));
        }

        fn path(&mut self, n: usize) {
            let points: Vec<[f32; 2]> = (0..n).map(|k| [k as f32, 0.0]).collect();
            self.put(wire::PATH, "struct:DashPathPoint[]", NtValue::Raw(wire::encode_path(&points)));
        }

        fn later(&mut self, ms: i64) {
            self.now += ms * MS;
            self.m.step(self.now);
        }
    }

    #[test]
    fn every_topic_decodes_from_the_robots_bytes() {
        let mut r = Robot::connected(CAP_FSD);
        r.drive(3);
        r.put(wire::CLOCK, "struct:DashClock", NtValue::Raw(vec![2, 1, 0x87, 0]));
        r.motion();
        r.path(16);
        r.put(wire::AUTO_OPTIONS, "string[]", NtValue::StringArray(vec!["Left".into(), "Right".into()]));
        r.put(wire::AUTO_SELECTED, "string", NtValue::String("Left".into()));
        r.put(wire::ACK, "int[]", NtValue::IntArray(vec![42, 0]));
        let m = &r.m;
        assert_eq!(m.hello().map(|h| (h.boot_id, h.has_fsd())), Some((7, true)));
        assert_eq!(m.drive_state(), Some(DriveState::Human));
        assert_eq!(m.robot().is_red, Some(true));
        assert_eq!(m.clock().unwrap().value.remaining_s, 135);
        assert_eq!(m.motion().unwrap().value.x, 2.0);
        assert_eq!(m.path().unwrap().value.len(), 16);
        assert_eq!(m.auto_options().unwrap(), ["Left", "Right"]);
        assert_eq!(m.auto_selected(), Some("Left"));
        assert_eq!(
            m.acks().collect::<Vec<_>>(),
            [&Ack {
                nonce: 42,
                result: AckResult::Applied
            }]
        );
        assert!(m.is_live());
        assert_eq!(m.notices(), []);
    }

    #[test]
    fn values_before_the_hello_wait_for_it() {
        let mut r = Robot::connected(0);
        r.m.set_connected(false);
        r.m.set_connected(true);
        r.drive(4);
        r.motion();
        assert_eq!(r.m.link(), Link::NoData, "no hello on this connection yet");
        r.put(wire::HELLO, "int[]", hello(7, 0));
        assert_eq!(r.m.drive_state(), Some(DriveState::Auto));
        assert!(r.m.is_live());
    }

    #[test]
    fn another_major_or_no_hello_is_never_read() {
        let mut r = Robot {
            m: DashModel::new(),
            now: 0,
        };
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", NtValue::IntArray(vec![2, 0, 2027, 0, 7, 0]));
        r.drive(3);
        r.motion();
        assert_eq!(r.m.drive_state(), None);
        assert_eq!(r.m.link(), Link::NoData);
        assert_eq!(r.m.notices(), [Notice::WrongMajor(2)]);

        let mut r = Robot {
            m: DashModel::new(),
            now: 0,
        };
        r.m.set_connected(true);
        r.drive(3);
        r.later(1999);
        assert_eq!(r.m.notices(), []);
        r.later(1);
        assert_eq!(r.m.notices(), [Notice::NoContract]);
        assert_eq!(r.m.drive_state(), None, "no data is never read as anything");

        r.put(wire::HELLO, "int[]", NtValue::IntArray(vec![1, 0, 2027, 0, 7]));
        assert_eq!(r.m.notices(), [Notice::NoContract, Notice::Fault(wire::HELLO.into())]);
    }

    #[test]
    fn wrong_types_sizes_and_schemas_are_contract_faults() {
        let mut r = Robot::connected(0);
        r.put(wire::STATE, "struct:DashState", state(3, 1));
        r.put(wire::STATE, "struct:DashState", NtValue::Raw(vec![4, 1, 0]));
        assert_eq!(r.m.drive_state(), Some(DriveState::Human), "the bad value is dropped");
        r.put(wire::CLOCK, "raw", NtValue::Raw(vec![2, 1, 0x87, 0]));
        assert_eq!(r.m.clock(), None);
        r.put("/.schema/struct:DashMotion", "structschema", NtValue::Raw(b"double x;double y".to_vec()));
        r.motion();
        assert_eq!(r.m.motion(), None);
        r.put("/.schema/struct:DashPathPoint", "structschema", NtValue::Raw(b"float x; float y".to_vec()));
        r.path(3);
        assert_eq!(r.m.path().unwrap().value.len(), 3, "whitespace does not matter");
        let faults: Vec<&str> = r.m.faults().collect();
        assert_eq!(faults, [wire::CLOCK, wire::MOTION, wire::STATE]);
    }

    #[test]
    fn drive_states_map_and_unknown_ones_hold() {
        let mut r = Robot::connected(CAP_FSD);
        for (b, s) in [
            (1, DriveState::Parked),
            (2, DriveState::Hold),
            (3, DriveState::Human),
            (4, DriveState::Auto),
            (5, DriveState::Fsd),
            (6, DriveState::Test),
            (7, DriveState::Fault),
            (8, DriveState::Estop),
        ] {
            r.drive(b);
            assert_eq!(r.m.drive_state(), Some(s));
        }
        r.drive(3);
        r.drive(99);
        assert_eq!(r.m.drive_state(), Some(DriveState::Human), "held");
        assert_eq!(r.m.notices(), [Notice::DriveUnknown(99)]);
        r.drive(0);
        assert_eq!(r.m.drive_state(), Some(DriveState::Human));
        assert_eq!(r.m.notices(), [Notice::DriveUnset]);

        let mut r = Robot::connected(0);
        r.drive(5);
        assert_eq!(r.m.drive_state(), Some(DriveState::Fsd), "still the truth about who drives");
        assert_eq!(r.m.notices(), [Notice::FsdWithoutCapability]);
    }

    #[test]
    fn link_loss_holds_the_view_and_dims_the_robot() {
        let mut r = Robot::connected(0);
        r.drive(7);
        r.motion();
        assert!(r.m.robot().pose_is_live);
        r.later(499);
        assert_eq!(r.m.link(), Link::Live);
        r.later(1);
        assert_eq!(r.m.link(), Link::Stale);
        let held = r.m.robot();
        assert_eq!(held.state, Some(DriveState::Fault), "a mid-match disable keeps the field up");
        assert!(!held.pose_is_live);
        assert_eq!(held.pose.unwrap().x, 2.0, "not advanced while stale");
        r.m.set_connected(false);
        assert_eq!(r.m.link(), Link::NoLink);
        assert_eq!(r.m.robot().state, Some(DriveState::Fault));
    }

    #[test]
    fn the_pose_is_advanced_by_velocity_for_at_most_100_ms() {
        let mut r = Robot::connected(0);
        r.motion();
        r.later(50);
        assert!((r.m.robot().pose.unwrap().x - 2.05).abs() < 1e-6);
        r.later(150);
        assert!((r.m.robot().pose.unwrap().x - 2.1).abs() < 1e-6);
        r.put(wire::MOTION, "struct:DashMotion", motion(3.0, 0.0, false));
        assert!(!r.m.robot().pose_is_live, "not localized");
    }

    #[test]
    fn the_clock_is_smooth_between_ticks_and_estimated_without_the_link() {
        let mut r = Robot::connected(0);
        r.motion();
        r.put(wire::CLOCK, "struct:DashClock", NtValue::Raw(vec![2, 1, 100, 0]));
        r.later(400);
        let v = r.m.clock_view().unwrap();
        assert!((v.left_s - 99.6).abs() < 1e-9 && !v.estimated);
        r.motion();
        r.later(300);
        r.motion();
        r.later(400);
        assert!((r.m.clock_view().unwrap().left_s - 98.9).abs() < 1e-9, "no hold for a late tick");
        r.motion();
        r.later(300);
        assert_eq!(r.m.clock_view().unwrap().left_s, 98.75, "a lost tick does");
        r.m.set_connected(false);
        r.later(4000);
        let v = r.m.clock_view().unwrap();
        assert!(v.estimated);
        assert!((v.left_s - 94.6).abs() < 1e-9);

        let mut r = Robot::connected(0);
        r.put(wire::CLOCK, "struct:DashClock", NtValue::Raw(vec![2, 0, 3, 0]));
        r.later(5000);
        assert_eq!(r.m.clock_view().unwrap().left_s, 3.0, "stopped");
        r.put(wire::CLOCK, "struct:DashClock", NtValue::Raw(vec![0, 0, 0xFF, 0xFF]));
        assert_eq!(r.m.clock_view(), None, "no clock, no timer");
    }

    fn clock_tick(remaining: u16) -> NtValue {
        let [lo, hi] = remaining.to_le_bytes();
        NtValue::Raw(vec![2, 1, lo, hi])
    }

    #[test]
    fn the_live_clock_runs_down_every_frame_through_late_and_jittery_ticks() {
        for frame_us in [8_333, 16_667] {
            let mut r = Robot::connected(0);
            let mut seed = 0x2545_F491_4F6C_DD1Du64;
            let mut rand_us = |max: i64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % max as u64) as i64
            };
            let start = r.now;
            let ticks: Vec<(i64, i64, u16)> = (0..20)
                .map(|k| {
                    let stamp = start + k * 1_000_000 + rand_us(20_000);
                    (stamp, stamp + 5_000 + rand_us(115_000), 120 - k as u16)
                })
                .collect();
            let mut next = 0;
            let mut shown: Option<f64> = None;
            let mut now = start;
            while now < start + 19_500_000 {
                now += frame_us;
                r.now = now;
                r.m.step(now);
                r.motion();
                while next < ticks.len() && ticks[next].1 <= now {
                    let (stamp, _, left) = ticks[next];
                    r.m.ingest(wire::CLOCK, "struct:DashClock", &clock_tick(left), stamp);
                    next += 1;
                }
                let Some(v) = r.m.clock_view() else { continue };
                assert!(v.running && !v.estimated);
                let truth = 120.0 - (now - start) as f64 / 1e6;
                assert!((v.left_s - truth).abs() < 0.05, "{} s off at {now}", v.left_s - truth);
                if let Some(before) = shown {
                    let step = before - v.left_s;
                    let frame = frame_us as f64 / 1e6;
                    assert!(step > 0.0, "held or went back by {step} at {now}");
                    assert!((step - frame).abs() <= frame, "jumped {step} s in one frame at {now}");
                }
                shown = Some(v.left_s);
            }
        }
    }

    #[test]
    fn the_clock_follows_a_far_tick_or_one_after_a_dropout_at_once() {
        let mut r = Robot::connected(0);
        r.motion();
        r.put(wire::CLOCK, "struct:DashClock", clock_tick(100));
        r.later(400);
        r.motion();
        r.put(wire::CLOCK, "struct:DashClock", clock_tick(60));
        assert_eq!(r.m.clock_view().unwrap().left_s, 60.0);

        r.later(3000);
        assert!(r.m.clock_view().unwrap().estimated);
        r.motion();
        r.put(wire::CLOCK, "struct:DashClock", clock_tick(57));
        assert_eq!(r.m.clock_view().unwrap().left_s, 57.0, "no easing out of an estimate");
    }

    #[test]
    fn the_path_is_blue_under_ai_grey_for_fsd_robots_and_never_stale() {
        let mut r = Robot::connected(CAP_FSD);
        r.motion();
        r.drive(4);
        assert_eq!(r.m.path_shown(), PathShown::AutoAhead, "no /dash/path on this connection");
        r.path(16);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(p) if p.len() == 16));
        r.drive(5);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(_)));
        r.drive(3);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(_)), "grey ghost");
        for parked in [1, 2, 6, 7, 8] {
            r.drive(parked);
            assert_eq!(r.m.path_shown(), PathShown::Nothing);
        }
        r.drive(5);
        r.later(400);
        r.motion();
        r.later(101);
        assert_eq!(r.m.path_shown(), PathShown::Nothing, "older than 0.5 s");
        r.path(0);
        assert_eq!(r.m.path_shown(), PathShown::Nothing, "planner running, no plan");

        let mut r = Robot::connected(0);
        r.motion();
        r.drive(4);
        r.path(16);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(_)));
        r.drive(3);
        assert_eq!(r.m.path_shown(), PathShown::Nothing, "the auto path says nothing about FSD");
        r.drive(4);
        r.later(600);
        assert_eq!(r.m.path_shown(), PathShown::Nothing, "the link is stale");
    }

    #[test]
    fn a_new_boot_id_drops_motion_and_counts_a_restart() {
        let mut r = Robot::connected(0);
        r.motion();
        r.path(4);
        r.m.set_connected(false);
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(7, 0));
        assert_eq!(r.m.restarts(), 0);
        assert!(r.m.motion().is_some());
        r.m.set_connected(false);
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(8, 0));
        assert_eq!((r.m.restarts(), r.m.boot_id()), (1, Some(8)));
        assert!(r.m.motion().is_none());
    }

    #[test]
    fn options_are_kept_but_not_live_after_link_loss() {
        let mut r = Robot::connected(0);
        r.put(wire::AUTO_OPTIONS, "string[]", NtValue::StringArray(vec!["A".into()]));
        assert!(r.m.auto_live());
        r.m.set_connected(false);
        assert!(!r.m.auto_live());
        assert_eq!(r.m.auto_options().unwrap(), ["A"]);
    }
}
