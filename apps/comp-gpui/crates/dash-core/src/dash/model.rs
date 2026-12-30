//! The dashboard's model of the robot, fed decoded `/dash` values and the NT connection state, and
//! asked once per frame what to show. No NT access and no clock of its own, so it runs the same
//! from a robot, from a replay and under a frozen clock in tests.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use super::wire::{
    self, Ack, AckResult, Alliance, Caps, ContactKind, DashClock, DashFsd, DashFsdRefusal,
    DashFuel, DashMotion, DashPathMeta, DashRobot, DashState, Drive, DriveState, EndCue, EndReason,
    FsdStatus, FsdTarget, FuelSource, Hello, Period, RefusalSource, Safety, StructTopic, Trip,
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
/// A path value with no meta yet keeps the last paired visuals this long (section 9.3).
pub const META_WAIT_US: i64 = 200_000;
/// Missing meta, robots or FSD values become a fault or notice after this (section 4.2).
pub const OPTIONAL_WAIT_US: i64 = 2_000_000;
pub const SAFETY_HOLD_US: i64 = 500_000;
pub const ROBOTS_MAX_AGE_US: i64 = 500_000;
pub const ROBOTS_FADE_US: i64 = 200_000;
pub const ROBOTS_EXTRAPOLATE_MAX_US: i64 = 300_000;
pub const FUEL_MAX_AGE_US: i64 = 500_000;
/// Age above which a robot is drawn "coasting".
pub const ROBOT_COASTING_S: f64 = 0.5;
/// How long a drive change out of FSD waits for its `/dash/fsd` value (section 9.5).
pub const END_PAIR_WAIT_US: i64 = 100_000;
const METAS_KEPT: usize = 16;
const STATES_KEPT: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    Hello(Hello),
    State(DashState),
    Clock(DashClock),
    Motion(DashMotion),
    Path(Vec<[f32; 2]>),
    PathMeta(DashPathMeta),
    Robots(Vec<DashRobot>),
    Fuel(Arc<DashFuel>),
    Fsd(DashFsd),
    FsdRefusal(DashFsdRefusal),
    AutoOptions(Vec<String>),
    AutoSelected(String),
    Ack(Ack),
}

impl Sample {
    fn topic(&self) -> &'static str {
        match self {
            Sample::Hello(_) => wire::HELLO,
            Sample::State(_) => wire::STATE,
            Sample::Clock(_) => wire::CLOCK,
            Sample::Motion(_) => wire::MOTION,
            Sample::Path(_) => wire::PATH,
            Sample::PathMeta(_) => wire::PATH_META,
            Sample::Robots(_) => wire::ROBOTS,
            Sample::Fuel(_) => wire::FUEL,
            Sample::Fsd(_) => wire::FSD,
            Sample::FsdRefusal(_) => wire::FSD_REFUSAL,
            Sample::AutoOptions(_) => wire::AUTO_OPTIONS,
            Sample::AutoSelected(_) => wire::AUTO_SELECTED,
            Sample::Ack(_) => wire::ACK,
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

/// A value with its dashboard-clock time and its raw NT server timestamp, which is what pairs
/// values published in one robot loop.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamped<T> {
    pub value: T,
    pub at_us: i64,
    pub server_us: i64,
}

#[derive(Clone, Debug, PartialEq)]
struct PathPair {
    path: Vec<[f32; 2]>,
    meta: DashPathMeta,
    at_us: i64,
    server_us: i64,
}

/// Contact and safety cues for the path being shown (section 9.3). Present only while a meta is
/// paired with that path; which drive states cue what is the HUD's choice (contact in AUTO and
/// FSD, safety in FSD only).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathCues {
    pub meta: DashPathMeta,
    /// The strongest `safety` of every meta value received in the last `SAFETY_HOLD_US`, so a
    /// one-value step-in shows for at least that long.
    pub safety_held: Safety,
    /// How long a contact has been present in every paired value; 0 without one. The edge pulse
    /// waits for about 0.3 s.
    pub contact_for_us: i64,
}

/// One other robot to draw (section 9.4), sentinels resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackedRobot {
    pub id: u8,
    /// `Unknown` and `Other` are neutral grey.
    pub alliance: Alliance,
    /// Blue-origin metres, advanced by velocity for at most `ROBOTS_EXTRAPOLATE_MAX_US`.
    pub position_m: [f64; 2],
    pub velocity_mps: Option<[f64; 2]>,
    /// `None`: a heading-free marker. Always `None` from PWRDrive.
    pub heading_rad: Option<f64>,
    /// Halo radius: 1-sigma position error.
    pub sigma_m: f64,
    /// 0 to 1; `None` is unknown (outline only).
    pub confidence: Option<f64>,
    pub age_s: f64,
    /// Not seen by a camera for over `ROBOT_COASTING_S`.
    pub coasting: bool,
    /// The robot the paired path meta predicts contact with: `Robot` or `Partner`.
    pub contact: Option<ContactKind>,
    pub wire: DashRobot,
}

/// What `/dash/robots` says to draw now. Empty when nothing is to be drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RobotsView {
    pub robots: Vec<TrackedRobot>,
    /// 1 while live; falls to 0 over `ROBOTS_FADE_US` once the value is too old, the link is
    /// stale or lost, or the topic is unpublished.
    pub opacity: f32,
}

/// The robot's FSD settings and status from `/dash/fsd` (section 9.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FsdView {
    pub status: FsdStatus,
    pub trip: Trip,
    /// The pin, when a trip is active or just arrived.
    pub target: Option<FsdTarget>,
    /// The stance slider's value, clamped to -100 to 100.
    pub stance: i8,
    /// Why FSD last ended. History only: cue ends from [`DashModel::fsd_end`].
    pub ended: EndReason,
    /// Received on this connection with the link live. Otherwise show it read-only, dimmed.
    pub live: bool,
    pub wire: DashFsd,
}

/// A drive change out of FSD, with the reason from the `/dash/fsd` value of the same
/// timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsdEnd {
    /// Counts up from 1 per end on this model: a new value is a new end to cue.
    pub seq: u32,
    pub at_us: i64,
    pub to: DriveState,
    /// `None`: no `/dash/fsd` value came with it, the reason is unknown.
    pub reason: Option<EndReason>,
}

impl FsdEnd {
    pub fn cue(&self) -> EndCue {
        self.reason.map_or(EndCue::FallingChime, EndReason::cue)
    }
}

/// A refused FSD engage the robot reported on this connection after subscribing (section 9.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsdRefusal {
    /// Counts new refusals in this dashboard run, so a screen can tell a new one from the last.
    pub seq: u32,
    pub at_us: i64,
    pub reason: AckResult,
    pub source: RefusalSource,
}

#[derive(Clone, Copy, Debug)]
struct PendingEnd {
    server_us: i64,
    to: DriveState,
    at_us: i64,
    noticed_us: i64,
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
    FsdCmdWithoutFsd,
    RefusalsWithoutFsd,
    UnknownRefusalSource(u8),
    PerceptionNotPublishing,
    UnknownFsdStatus(u8),
    UnknownTrip(u8),
    FsdValueClamped,
    Fault(String),
}

impl Notice {
    pub fn text(&self) -> String {
        match self {
            Notice::NoContract => "Robot has no dashboard contract".into(),
            Notice::WrongMajor(n) => {
                format!(
                    "Robot speaks dash {n}, this dashboard speaks {}",
                    wire::CORE_MAJOR
                )
            }
            Notice::DriveUnset => "Contract fault: drive state 0".into(),
            Notice::DriveUnknown(n) => format!("Unknown drive state {n}"),
            Notice::FsdWithoutCapability => "Contract fault: FSD without the FSD capability".into(),
            Notice::FsdCmdWithoutFsd => "Contract fault: FSD_CMD without the FSD capability".into(),
            Notice::RefusalsWithoutFsd => {
                "Contract fault: REFUSALS without the FSD capability".into()
            }
            Notice::UnknownRefusalSource(n) => format!("Unknown refusal source {n}"),
            Notice::PerceptionNotPublishing => "Perception not publishing".into(),
            Notice::UnknownFsdStatus(n) => format!("Unknown FSD status {n}"),
            Notice::UnknownTrip(n) => format!("Unknown trip {n}"),
            Notice::FsdValueClamped => "FSD stance or heading out of range, shown clamped".into(),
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
    hello_at_us: i64,
    held: Vec<(Sample, i64, i64)>,
    drive: Option<Drive>,
    state: Option<DriveState>,
    state_fresh: bool,
    states: VecDeque<(i64, DriveState)>,
    fsd_sessions: u32,
    heard_server_us: Option<i64>,
    is_red: Option<bool>,
    clock: Option<Timed<DashClock>>,
    clock_blend: Option<ClockBlend>,
    motion: Option<Timed<DashMotion>>,
    motion_arrived_us: Option<i64>,
    path: Option<Timed<Vec<[f32; 2]>>>,
    path_server_us: i64,
    path_arrived_us: i64,
    first_path_us: Option<i64>,
    meta_seen: bool,
    metas: VecDeque<Stamped<DashPathMeta>>,
    paired: Option<PathPair>,
    safety_seen: VecDeque<(i64, Safety)>,
    safety_steps: u32,
    last_paired_safety: Safety,
    contact_since_us: Option<i64>,
    robots: Option<Stamped<Vec<DashRobot>>>,
    robots_fresh: bool,
    robots_unpublished_us: Option<i64>,
    fuel: Option<Timed<Arc<DashFuel>>>,
    fsd: Option<Stamped<DashFsd>>,
    fsd_fresh: bool,
    fsd_check: Option<(i64, i64)>,
    pending_end: Option<PendingEnd>,
    fsd_end: Option<FsdEnd>,
    subscribed_server_us: Option<i64>,
    refusal_baseline: Option<u8>,
    refusal: Option<FsdRefusal>,
    unknown_refusal_source: Option<u8>,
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

    /// Also settles what waits on a later value: the `/dash/fsd` value of a drive change out of
    /// FSD, and the valid-combination check of a `/dash/fsd` value.
    pub fn step(&mut self, now_us: i64) {
        self.now_us = now_us;
        if let Some((server_us, noticed)) = self.fsd_check
            && now_us - noticed >= END_PAIR_WAIT_US
        {
            self.fsd_check = None;
            if let Some(state) = self.state {
                self.check_fsd(server_us, state);
            }
        }
        if let Some(p) = self.pending_end
            && now_us - p.noticed_us >= END_PAIR_WAIT_US
        {
            self.end_fsd(p, None);
        }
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
        self.state_fresh = false;
        self.first_path_us = None;
        self.meta_seen = false;
        self.metas.clear();
        self.paired = None;
        self.contact_since_us = None;
        self.robots_fresh = false;
        self.robots_unpublished_us = None;
        self.fuel = None;
        self.fsd_fresh = false;
        self.fsd_check = None;
        self.pending_end = None;
        self.subscribed_server_us = None;
        self.heard_server_us = None;
        self.refusal_baseline = None;
        self.unknown_refusal_source = None;
        if connected {
            self.faults.clear();
            self.bad_schemas.clear();
        }
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    /// The synced server time at which this connection subscribed. Refusals stamped before it
    /// are history (section 9.6, dashboard rule 3). Without it, values from before the
    /// connection on the dashboard's clock are.
    pub fn set_subscribed_at(&mut self, server_us: i64) {
        self.subscribed_server_us = Some(server_us);
    }

    /// One NT value of a `/dash` topic or a `/.schema/struct:Dash*` topic. `at_us` is the value's
    /// NT timestamp on the dashboard's clock.
    pub fn ingest(&mut self, topic: &str, type_str: &str, value: &NtValue, at_us: i64) {
        self.ingest_at(topic, type_str, value, at_us, at_us);
    }

    /// [`Self::ingest`] with the value's raw NT server timestamp, which pairs path and meta,
    /// meta and robots, and state and `/dash/fsd` values published in one robot loop.
    pub fn ingest_at(
        &mut self,
        topic: &str,
        type_str: &str,
        value: &NtValue,
        at_us: i64,
        server_us: i64,
    ) {
        if let Some(name) = topic.strip_prefix("/.schema/struct:") {
            self.check_schema(name, value);
            return;
        }
        let Some(sample) = self.decode(topic, type_str, value) else {
            return;
        };
        self.apply_at(sample, at_us, server_us);
    }

    /// The robot's publisher went away: NT unannounced the topic.
    pub fn unpublish(&mut self, topic: &str) {
        self.held.retain(|(s, _, _)| s.topic() != topic);
        match topic {
            wire::PATH if self.path.is_some() => {
                self.path = Some(Timed {
                    value: Vec::new(),
                    at_us: self.now_us,
                });
                self.path_server_us = i64::MIN;
                self.path_arrived_us = self.now_us;
            }
            wire::ROBOTS => self.robots_unpublished_us = Some(self.now_us),
            wire::FUEL => self.fuel = None,
            _ => {}
        }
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
            (wire::HELLO, NtValue::IntArray(v)) if type_str == "int[]" => {
                Hello::decode(v).map(Sample::Hello)
            }
            (wire::AUTO_OPTIONS, NtValue::StringArray(v)) => Some(Sample::AutoOptions(v.clone())),
            (wire::AUTO_SELECTED, NtValue::String(s)) if type_str == "string" => {
                Some(Sample::AutoSelected(s.clone()))
            }
            (wire::ACK, NtValue::IntArray(v)) if type_str == "int[]" => {
                Ack::decode(v).map(Sample::Ack)
            }
            (wire::HELLO | wire::AUTO_OPTIONS | wire::AUTO_SELECTED | wire::ACK, _) => None,
            _ => return None,
        };
        sample.or_else(|| self.fault(topic))
    }

    fn decode_struct(
        &mut self,
        s: &StructTopic,
        type_str: &str,
        value: &NtValue,
    ) -> Option<Sample> {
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
            wire::PATH_META => DashPathMeta::decode(b).map(Sample::PathMeta),
            wire::ROBOTS => wire::decode_robots(b).map(Sample::Robots),
            wire::FUEL => DashFuel::decode(b).map(|f| Sample::Fuel(Arc::new(f))),
            wire::FSD => DashFsd::decode(b).map(Sample::Fsd),
            wire::FSD_REFUSAL => DashFsdRefusal::decode(b).map(Sample::FsdRefusal),
            _ => wire::decode_path(b).map(Sample::Path),
        };
        sample.or_else(|| self.fault(s.topic))
    }

    /// Values before this connection's hello wait for it, so that nothing is read from a robot
    /// that turns out to speak another major.
    pub fn apply(&mut self, sample: Sample, at_us: i64) {
        self.apply_at(sample, at_us, at_us);
    }

    pub fn apply_at(&mut self, sample: Sample, at_us: i64, server_us: i64) {
        if !self.connected {
            return;
        }
        self.heard_server_us = self.heard_server_us.max(Some(server_us));
        if let Sample::Hello(hello) = sample {
            self.take_hello(hello);
            return;
        }
        if !self.hello_fresh {
            let topic = sample.topic();
            if !matches!(sample, Sample::Ack(_) | Sample::FsdRefusal(_)) {
                self.held.retain(|(s, _, _)| s.topic() != topic);
            }
            self.held.push((sample, at_us, server_us));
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
                    self.take_state(state, at_us, server_us);
                }
                self.is_red = s.is_red;
            }
            Sample::Clock(c) => self.take_clock(c, at_us),
            Sample::Motion(m) => {
                self.motion = Some(Timed { value: m, at_us });
                self.motion_arrived_us = Some(self.now_us);
            }
            Sample::Path(p) => self.take_path(p, at_us, server_us),
            Sample::PathMeta(m) => self.take_meta(m, at_us, server_us),
            Sample::Robots(r) => {
                self.robots = Some(Stamped {
                    value: r,
                    at_us,
                    server_us,
                });
                self.robots_fresh = true;
                self.robots_unpublished_us = None;
            }
            Sample::Fuel(f) => self.take_fuel(f, at_us),
            Sample::Fsd(f) => self.take_fsd(f, at_us, server_us),
            Sample::FsdRefusal(r) => self.take_refusal(r, at_us, server_us),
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

    fn take_fuel(&mut self, fuel: Arc<DashFuel>, at_us: i64) {
        let value = match self.fuel.take() {
            Some(old) if old.value == fuel => old.value,
            _ => fuel,
        };
        self.fuel = Some(Timed { value, at_us });
    }

    fn take_state(&mut self, state: DriveState, at_us: i64, server_us: i64) {
        let was = self.reported_state();
        if state == DriveState::Fsd && was != Some(DriveState::Fsd) {
            self.fsd_sessions += 1;
        }
        self.state = Some(state);
        self.state_fresh = true;
        self.states.push_back((server_us, state));
        if self.states.len() > STATES_KEPT {
            self.states.pop_front();
        }
        if let Some((check_us, _)) = self.fsd_check
            && check_us == server_us
        {
            self.fsd_check = None;
            self.check_fsd(server_us, state);
        }
        if was == Some(DriveState::Fsd) && state != DriveState::Fsd {
            let p = PendingEnd {
                server_us,
                to: state,
                at_us,
                noticed_us: self.now_us,
            };
            match self
                .fsd
                .as_ref()
                .filter(|f| self.fsd_fresh && f.server_us == server_us)
            {
                Some(f) => {
                    let reason = f.value.ended;
                    self.end_fsd(p, Some(reason));
                }
                None if !self.caps().fsd_cmd => self.end_fsd(p, None),
                None => self.pending_end = Some(p),
            }
        }
    }

    fn end_fsd(&mut self, p: PendingEnd, reason: Option<EndReason>) {
        self.pending_end = None;
        self.fsd_end = Some(FsdEnd {
            seq: self.fsd_end.map_or(1, |e| e.seq + 1),
            at_us: p.at_us,
            to: p.to,
            reason,
        });
    }

    fn take_fsd(&mut self, fsd: DashFsd, at_us: i64, server_us: i64) {
        self.fsd = Some(Stamped {
            value: fsd,
            at_us,
            server_us,
        });
        self.fsd_fresh = true;
        if let Some(p) = self.pending_end.filter(|p| p.server_us == server_us) {
            self.end_fsd(p, Some(fsd.ended));
        }
        match self.states.iter().rev().find(|(ts, _)| *ts == server_us) {
            Some(&(_, state)) => self.check_fsd(server_us, state),
            None => self.fsd_check = Some((server_us, self.now_us)),
        }
    }

    fn take_refusal(&mut self, r: DashFsdRefusal, at_us: i64, server_us: i64) {
        if !self.caps().refusals {
            return;
        }
        let history = match self.subscribed_server_us {
            Some(t) => server_us < t,
            None => at_us < self.connected_at_us,
        };
        let seen = self.refusal_baseline == Some(r.seq);
        self.refusal_baseline = Some(r.seq);
        if history || seen {
            return;
        }
        self.unknown_refusal_source = match r.source {
            RefusalSource::Unknown(n) => Some(n),
            _ => None,
        };
        self.refusal = Some(FsdRefusal {
            seq: self.refusal.map_or(1, |e| e.seq + 1),
            at_us,
            reason: r.reason,
            source: r.source,
        });
    }

    fn check_fsd(&mut self, server_us: i64, state: DriveState) {
        let Some(f) = self.fsd.as_ref().filter(|f| f.server_us == server_us) else {
            return;
        };
        if f.value.conforms_with(state) == Some(false) {
            self.faults.insert(wire::FSD.to_owned());
        }
    }

    fn take_path(&mut self, path: Vec<[f32; 2]>, at_us: i64, server_us: i64) {
        self.path = Some(Timed { value: path, at_us });
        self.path_server_us = server_us;
        self.path_arrived_us = self.now_us;
        self.first_path_us.get_or_insert(self.now_us);
        if let Some(m) = self.metas.iter().rev().find(|m| m.server_us == server_us) {
            let meta = m.value;
            self.pair(meta);
        }
    }

    fn take_meta(&mut self, meta: DashPathMeta, at_us: i64, server_us: i64) {
        self.meta_seen = true;
        self.metas.push_back(Stamped {
            value: meta,
            at_us,
            server_us,
        });
        if self.metas.len() > METAS_KEPT {
            self.metas.pop_front();
        }
        self.safety_seen
            .retain(|(t, _)| self.now_us - *t < SAFETY_HOLD_US);
        self.safety_seen.push_back((self.now_us, meta.safety));
        if self.path.is_some() && self.path_server_us == server_us {
            self.pair(meta);
        }
    }

    fn pair(&mut self, meta: DashPathMeta) {
        let Some(path) = &self.path else { return };
        self.paired = Some(PathPair {
            path: path.value.clone(),
            meta,
            at_us: path.at_us,
            server_us: self.path_server_us,
        });
        if self.last_paired_safety == Safety::None && meta.safety != Safety::None {
            self.safety_steps += 1;
        }
        self.last_paired_safety = meta.safety;
        if !meta.has_contact() {
            self.contact_since_us = None;
        } else if self.contact_since_us.is_none() {
            self.contact_since_us = Some(self.now_us);
        }
    }

    fn take_clock(&mut self, clock: DashClock, at_us: i64) {
        let before = self.clock_view();
        self.clock = Some(Timed {
            value: clock,
            at_us,
        });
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
            self.metas.clear();
            self.paired = None;
            self.robots = None;
            self.fuel = None;
            self.fsd = None;
            self.pending_end = None;
            self.refusal_baseline = None;
            self.states.clear();
        }
        self.hello = Some(hello);
        self.hello_fresh = true;
        self.hello_at_us = self.now_us;
        for (sample, at_us, server_us) in std::mem::take(&mut self.held) {
            self.apply_at(sample, at_us, server_us);
        }
    }

    fn compatible(&self) -> bool {
        self.hello.is_some_and(|h| h.core_major == wire::CORE_MAJOR)
    }

    /// The robot's hello on this connection, when it speaks this dashboard's major.
    pub fn hello(&self) -> Option<&Hello> {
        self.hello
            .as_ref()
            .filter(|_| self.hello_fresh && self.compatible())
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

    /// The robot's capabilities from its last hello. All clear before any hello and for a 1.0
    /// robot, which sends bits 1 to 3 clear.
    pub fn caps(&self) -> Caps {
        self.hello.map(|h| h.caps()).unwrap_or_default()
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

    /// The drive state, once the robot has sent it on this connection.
    pub fn reported_state(&self) -> Option<DriveState> {
        self.state.filter(|_| self.state_fresh)
    }

    /// Which stretch of FSD the robot reports now. One seen again after a reconnect counts as new.
    pub fn fsd_session(&self) -> Option<u32> {
        (self.reported_state() == Some(DriveState::Fsd)).then_some(self.fsd_sessions)
    }

    /// The newest NT server timestamp of a value from this connection.
    pub fn heard_server_us(&self) -> Option<i64> {
        self.heard_server_us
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

    /// The match clock keeps running down here without the robot, until it reaches zero.
    pub fn counting_down(&self) -> bool {
        self.clock_view().is_some_and(|c| c.estimated && c.left_s > 0.0)
    }

    pub fn path(&self) -> Option<&Timed<Vec<[f32; 2]>>> {
        self.path.as_ref()
    }

    /// The pair the shown path is drawn from: the newest path's own meta, or while that meta is
    /// still in a later flush, the last pair for up to `META_WAIT_US`.
    fn shown_pair(&self) -> Option<&PathPair> {
        let pair = self.paired.as_ref().filter(|_| self.caps().path_meta)?;
        let newest = self.path.is_some() && pair.server_us == self.path_server_us;
        (newest || self.now_us - self.path_arrived_us < META_WAIT_US).then_some(pair)
    }

    /// Cues for the path [`Self::path_shown`] returns, `None` when it is drawn without them: no
    /// `PATH_META`, no meta for it within `META_WAIT_US`, or no path shown.
    pub fn path_cues(&self) -> Option<PathCues> {
        if !matches!(self.path_shown(), PathShown::Rolling(_)) {
            return None;
        }
        let pair = self.shown_pair()?;
        let safety_held = self
            .safety_seen
            .iter()
            .filter(|(t, _)| self.now_us - *t < SAFETY_HOLD_US)
            .fold(pair.meta.safety, |a, (_, s)| a.stronger(*s));
        Some(PathCues {
            meta: pair.meta,
            safety_held,
            contact_for_us: self.contact_since_us.map_or(0, |t| self.now_us - t),
        })
    }

    /// Times a paired meta's `safety` went from NONE to anything else: the debug counter.
    pub fn safety_steps(&self) -> u32 {
        self.safety_steps
    }

    pub fn path_meta(&self) -> Option<&Stamped<DashPathMeta>> {
        self.metas.back()
    }

    pub fn robots_value(&self) -> Option<&Stamped<Vec<DashRobot>>> {
        self.robots.as_ref()
    }

    /// When the robots value stops being drawn and starts to fade.
    fn robots_hidden_at(&self, r: &Stamped<Vec<DashRobot>>) -> i64 {
        let mut at = r.at_us + ROBOTS_MAX_AGE_US;
        if !self.connected {
            at = at.min(self.connected_at_us);
        } else if !self.robots_fresh || self.hello().is_none() {
            at = i64::MIN;
        } else {
            at = at.min(
                self.motion_arrived_us
                    .map_or(i64::MIN, |t| t + STALE_AFTER_US),
            );
        }
        if let Some(t) = self.robots_unpublished_us {
            at = at.min(t);
        }
        at
    }

    /// The other robots to draw now (section 9.4): none in PARKED, TEST, FAULT or ESTOP, faded
    /// out over `ROBOTS_FADE_US` once their value passes 0.5 s, the link goes stale or is lost,
    /// or the topic is unpublished. An empty list from a live value means "tracking nobody".
    pub fn robots(&self) -> RobotsView {
        let Some(r) = &self.robots else {
            return RobotsView::default();
        };
        if matches!(
            self.state,
            Some(DriveState::Parked | DriveState::Test | DriveState::Fault | DriveState::Estop)
        ) {
            return RobotsView::default();
        }
        let hidden_at = self.robots_hidden_at(r);
        let opacity = if self.now_us < hidden_at {
            1.0
        } else {
            1.0 - (self.now_us.saturating_sub(hidden_at)) as f32 / ROBOTS_FADE_US as f32
        };
        if opacity <= 0.0 {
            return RobotsView::default();
        }
        let contact = self
            .metas
            .iter()
            .rev()
            .find(|m| m.server_us == r.server_us)
            .map(|m| m.value);
        let dt = (self.now_us - r.at_us).clamp(0, ROBOTS_EXTRAPOLATE_MAX_US) as f64 / 1e6;
        let robots = r
            .value
            .iter()
            .map(|w| {
                let velocity_mps = w.velocity_mps();
                let [x, y] = w.position_m();
                let [vx, vy] = velocity_mps.unwrap_or_default();
                TrackedRobot {
                    id: w.id,
                    alliance: w.alliance,
                    position_m: [x + vx * dt, y + vy * dt],
                    velocity_mps,
                    heading_rad: w.heading_rad(),
                    sigma_m: w.sigma_m(),
                    confidence: w.confidence(),
                    age_s: w.age_s(),
                    coasting: w.age_s() > ROBOT_COASTING_S,
                    contact: contact
                        .filter(|m| m.contact_robot_id() == Some(w.id))
                        .map(|m| m.contact_kind),
                    wire: *w,
                }
            })
            .collect();
        RobotsView { robots, opacity }
    }

    /// The ball map to draw now, whatever the drive state. `None` hides it: no `FUEL` capability,
    /// an unknown source, a value over `FUEL_MAX_AGE_US` old, or no topic on this connection. While
    /// the cells stay the same so does the `Arc`, so `Arc::ptr_eq` tells whether to redraw.
    pub fn fuel(&self) -> Option<&Arc<DashFuel>> {
        let fuel = self.fuel.as_ref().filter(|_| self.connected)?;
        let shown = self.hello()?.caps().fuel
            && self.now_us - fuel.at_us <= FUEL_MAX_AGE_US
            && !matches!(fuel.value.source, FuelSource::Unknown(_));
        shown.then_some(&fuel.value)
    }

    /// `None` without `FSD_CMD` or before the first value: no pin and no stance slider.
    pub fn fsd(&self) -> Option<FsdView> {
        let f = self.fsd.as_ref().filter(|_| self.caps().fsd_cmd)?;
        let v = f.value;
        Some(FsdView {
            status: v.status,
            trip: v.trip,
            target: v.target(),
            stance: v.stance(),
            ended: v.ended,
            live: self.fsd_fresh && self.is_live(),
            wire: v,
        })
    }

    pub fn fsd_value(&self) -> Option<&Stamped<DashFsd>> {
        self.fsd.as_ref()
    }

    /// A `/dash/fsd` value has arrived on this connection.
    pub fn fsd_fresh(&self) -> bool {
        self.connected && self.fsd_fresh
    }

    /// The last drive change out of FSD this model saw, paired with its reason. Ends are only
    /// ever made from an observed drive change, never from an `ended` read at subscribe time.
    pub fn fsd_end(&self) -> Option<FsdEnd> {
        self.fsd_end
    }

    /// The last new refused engage. Never one that was already current when this connection
    /// subscribed, so a reconnect does not replay it.
    pub fn fsd_refusal(&self) -> Option<FsdRefusal> {
        self.refusal
    }

    /// Blue under AUTO and FSD, grey under HUMAN from a robot that declares FSD, else nothing.
    /// The renderer colours it from the drive mode it is sent.
    pub fn path_shown(&self) -> PathShown {
        if !self.is_live() {
            return PathShown::Nothing;
        }
        let held = self
            .shown_pair()
            .filter(|p| p.server_us != self.path_server_us);
        let rolling = || {
            let (points, at_us) = match (held, &self.path) {
                (Some(p), _) => (&p.path, p.at_us),
                (None, Some(p)) => (&p.value, p.at_us),
                (None, None) => return PathShown::Nothing,
            };
            if self.now_us - at_us <= PATH_MAX_AGE_US && points.len() >= 2 {
                PathShown::Rolling(points.clone())
            } else {
                PathShown::Nothing
            }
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
                Some(h) if h.core_major != wire::CORE_MAJOR => {
                    out.push(Notice::WrongMajor(h.core_major))
                }
                None if self.now_us - self.connected_at_us >= HELLO_WAIT_US => {
                    out.push(Notice::NoContract)
                }
                _ => {}
            }
        }
        match self.drive {
            Some(Drive::Unset) => out.push(Notice::DriveUnset),
            Some(Drive::Unknown(n)) => out.push(Notice::DriveUnknown(n)),
            Some(Drive::Known(DriveState::Fsd)) if !self.has_fsd() => {
                out.push(Notice::FsdWithoutCapability)
            }
            _ => {}
        }
        let caps = self.caps();
        if caps.fsd_cmd_without_fsd {
            out.push(Notice::FsdCmdWithoutFsd);
        }
        if caps.refusals_without_fsd {
            out.push(Notice::RefusalsWithoutFsd);
        }
        if let Some(n) = self.unknown_refusal_source {
            out.push(Notice::UnknownRefusalSource(n));
        }
        let mut faults = self.faults.clone();
        if self.connected && self.hello().is_some() {
            let waited = self.now_us - self.hello_at_us >= OPTIONAL_WAIT_US;
            if caps.robots && !self.robots_fresh && waited {
                out.push(Notice::PerceptionNotPublishing);
            }
            if caps.fsd_cmd && !self.fsd_fresh && waited {
                faults.insert(wire::FSD.to_owned());
            }
            if caps.path_meta
                && !self.meta_seen
                && self
                    .first_path_us
                    .is_some_and(|t| self.now_us - t >= OPTIONAL_WAIT_US)
            {
                faults.insert(wire::PATH_META.to_owned());
            }
        }
        if let Some(f) = self.fsd().map(|f| f.wire) {
            if let FsdStatus::Unknown(n) = f.status {
                out.push(Notice::UnknownFsdStatus(n));
            }
            if let Trip::Unknown(n) = f.trip {
                out.push(Notice::UnknownTrip(n));
            }
            if f.out_of_range() {
                out.push(Notice::FsdValueClamped);
            }
        }
        out.extend(faults.into_iter().map(Notice::Fault));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::wire::{AckResult, CAP_FSD};

    const _: () =
        assert!(wire::CAP_FSD | wire::CAP_ROBOTS | wire::CAP_FSD_CMD | wire::CAP_PATH_META == 15);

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
            self.put(
                wire::PATH,
                "struct:DashPathPoint[]",
                NtValue::Raw(wire::encode_path(&points)),
            );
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
        r.put(
            wire::CLOCK,
            "struct:DashClock",
            NtValue::Raw(vec![2, 1, 0x87, 0]),
        );
        r.motion();
        r.path(16);
        r.put(
            wire::AUTO_OPTIONS,
            "string[]",
            NtValue::StringArray(vec!["Left".into(), "Right".into()]),
        );
        r.put(
            wire::AUTO_SELECTED,
            "string",
            NtValue::String("Left".into()),
        );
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
        assert_eq!(r.m.reported_state(), None);
        r.put(wire::HELLO, "int[]", hello(7, 0));
        assert_eq!(r.m.drive_state(), Some(DriveState::Auto));
        assert_eq!(r.m.reported_state(), Some(DriveState::Auto));
        assert!(r.m.is_live());
    }

    #[test]
    fn another_major_or_no_hello_is_never_read() {
        let mut r = Robot {
            m: DashModel::new(),
            now: 0,
        };
        r.m.set_connected(true);
        r.put(
            wire::HELLO,
            "int[]",
            NtValue::IntArray(vec![2, 0, 2027, 0, 7, 0]),
        );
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

        r.put(
            wire::HELLO,
            "int[]",
            NtValue::IntArray(vec![1, 0, 2027, 0, 7]),
        );
        assert_eq!(
            r.m.notices(),
            [Notice::NoContract, Notice::Fault(wire::HELLO.into())]
        );
    }

    #[test]
    fn wrong_types_sizes_and_schemas_are_contract_faults() {
        let mut r = Robot::connected(0);
        r.put(wire::STATE, "struct:DashState", state(3, 1));
        r.put(wire::STATE, "struct:DashState", NtValue::Raw(vec![4, 1, 0]));
        assert_eq!(
            r.m.drive_state(),
            Some(DriveState::Human),
            "the bad value is dropped"
        );
        r.put(wire::CLOCK, "raw", NtValue::Raw(vec![2, 1, 0x87, 0]));
        assert_eq!(r.m.clock(), None);
        r.put(
            "/.schema/struct:DashMotion",
            "structschema",
            NtValue::Raw(b"double x;double y".to_vec()),
        );
        r.motion();
        assert_eq!(r.m.motion(), None);
        r.put(
            "/.schema/struct:DashPathPoint",
            "structschema",
            NtValue::Raw(b"float x; float y".to_vec()),
        );
        r.path(3);
        assert_eq!(
            r.m.path().unwrap().value.len(),
            3,
            "whitespace does not matter"
        );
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
        assert_eq!(
            r.m.drive_state(),
            Some(DriveState::Fsd),
            "still the truth about who drives"
        );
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
        assert_eq!(
            held.state,
            Some(DriveState::Fault),
            "a mid-match disable keeps the field up"
        );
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
        r.put(
            wire::CLOCK,
            "struct:DashClock",
            NtValue::Raw(vec![2, 1, 100, 0]),
        );
        r.later(400);
        let v = r.m.clock_view().unwrap();
        assert!((v.left_s - 99.6).abs() < 1e-9 && !v.estimated);
        r.motion();
        r.later(300);
        r.motion();
        r.later(400);
        assert!(
            (r.m.clock_view().unwrap().left_s - 98.9).abs() < 1e-9,
            "no hold for a late tick"
        );
        r.motion();
        r.later(300);
        assert_eq!(r.m.clock_view().unwrap().left_s, 98.75, "a lost tick does");
        r.m.set_connected(false);
        r.later(4000);
        let v = r.m.clock_view().unwrap();
        assert!(v.estimated);
        assert!((v.left_s - 94.6).abs() < 1e-9);

        let mut r = Robot::connected(0);
        r.put(
            wire::CLOCK,
            "struct:DashClock",
            NtValue::Raw(vec![2, 0, 3, 0]),
        );
        r.later(5000);
        assert_eq!(r.m.clock_view().unwrap().left_s, 3.0, "stopped");
        r.put(
            wire::CLOCK,
            "struct:DashClock",
            NtValue::Raw(vec![0, 0, 0xFF, 0xFF]),
        );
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
                assert!(
                    (v.left_s - truth).abs() < 0.05,
                    "{} s off at {now}",
                    v.left_s - truth
                );
                if let Some(before) = shown {
                    let step = before - v.left_s;
                    let frame = frame_us as f64 / 1e6;
                    assert!(step > 0.0, "held or went back by {step} at {now}");
                    assert!(
                        (step - frame).abs() <= frame,
                        "jumped {step} s in one frame at {now}"
                    );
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
        assert_eq!(
            r.m.clock_view().unwrap().left_s,
            57.0,
            "no easing out of an estimate"
        );
    }

    #[test]
    fn the_path_is_blue_under_ai_grey_for_fsd_robots_and_never_stale() {
        let mut r = Robot::connected(CAP_FSD);
        r.motion();
        r.drive(4);
        assert_eq!(
            r.m.path_shown(),
            PathShown::AutoAhead,
            "no /dash/path on this connection"
        );
        r.path(16);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(p) if p.len() == 16));
        r.drive(5);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(_)));
        r.drive(3);
        assert!(
            matches!(r.m.path_shown(), PathShown::Rolling(_)),
            "grey ghost"
        );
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
        assert_eq!(
            r.m.path_shown(),
            PathShown::Nothing,
            "planner running, no plan"
        );

        let mut r = Robot::connected(0);
        r.motion();
        r.drive(4);
        r.path(16);
        assert!(matches!(r.m.path_shown(), PathShown::Rolling(_)));
        r.drive(3);
        assert_eq!(
            r.m.path_shown(),
            PathShown::Nothing,
            "the auto path says nothing about FSD"
        );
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

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    const ROBOT_7: &str = "07 01 D8 04 31 01 0F FD 80 08 5A 02";
    const ROBOT_12: &str = "0C 02 00 00 2A 03 80 80 A6 FF 23 FF";
    const META_ROBOT_7: &str = "F4 01 FA 00 02 07 3C 12 FF";
    const META_STEERED: &str = "00 00 00 00 20 00 00 07 FF";
    const META_STOPPED: &str = "36 01 F3 02 41 00 14 FF FF";
    const META_EMPTY: &str = "00 00 00 00 00 00 00 FF FF";

    impl Robot {
        fn put_at(&mut self, topic: &str, type_str: &str, v: NtValue, server_us: i64) {
            self.m.ingest_at(topic, type_str, &v, self.now, server_us);
        }

        fn robots(&mut self, bytes: &str, server_us: i64) {
            self.put_at(
                wire::ROBOTS,
                "struct:DashRobot[]",
                NtValue::Raw(hex(bytes)),
                server_us,
            );
        }

        fn meta(&mut self, bytes: &str, server_us: i64) {
            self.put_at(
                wire::PATH_META,
                "struct:DashPathMeta",
                NtValue::Raw(hex(bytes)),
                server_us,
            );
        }

        fn path_at(&mut self, n: usize, server_us: i64) {
            let points: Vec<[f32; 2]> = (0..n).map(|k| [k as f32, 0.0]).collect();
            self.put_at(
                wire::PATH,
                "struct:DashPathPoint[]",
                NtValue::Raw(wire::encode_path(&points)),
                server_us,
            );
        }

        fn fsd(&mut self, bytes: &str, server_us: i64) {
            self.put_at(
                wire::FSD,
                "struct:DashFsd",
                NtValue::Raw(hex(bytes)),
                server_us,
            );
        }

        fn drive_at(&mut self, drive: u8, server_us: i64) {
            self.put_at(wire::STATE, "struct:DashState", state(drive, 1), server_us);
        }

        fn live_for(&mut self, ms: i64) {
            for _ in 0..ms / 100 {
                self.later(100);
                self.motion();
            }
        }
    }

    fn rolling_len(m: &DashModel) -> Option<usize> {
        match m.path_shown() {
            PathShown::Rolling(p) => Some(p.len()),
            _ => None,
        }
    }

    #[test]
    fn a_1_0_robot_degrades_cleanly() {
        let mut r = Robot::connected(CAP_FSD);
        r.motion();
        r.drive_at(5, 1);
        r.path(16);
        r.live_for(3000);
        r.path(16);
        assert_eq!(
            r.m.caps(),
            Caps {
                fsd: true,
                ..Default::default()
            }
        );
        assert_eq!(r.m.robots(), RobotsView::default());
        assert_eq!(r.m.fsd(), None);
        assert_eq!(r.m.path_cues(), None, "no PATH_META: drawn without cues");
        assert_eq!(rolling_len(&r.m), Some(16));
        assert_eq!(r.m.notices(), [], "nothing is reported missing");
        r.drive_at(3, 2);
        let end = r.m.fsd_end().unwrap();
        assert_eq!(
            (end.seq, end.to, end.reason),
            (1, DriveState::Human, None),
            "no FSD_CMD: no wait"
        );
        assert_eq!(end.cue(), EndCue::FallingChime);
    }

    #[test]
    fn robots_are_drawn_extrapolated_and_fade_out_when_old() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(3);
        r.robots(&format!("{ROBOT_7} {ROBOT_12}"), 1);
        let v = r.m.robots();
        assert_eq!((v.robots.len(), v.opacity), (2, 1.0));
        let a = v.robots[0];
        assert_eq!(
            (a.id, a.alliance, a.position_m),
            (7, Alliance::Red, [12.4, 3.05])
        );
        assert_eq!(
            (a.heading_rad, a.confidence, a.coasting, a.contact),
            (None, Some(0.9), false, None)
        );
        let b = v.robots[1];
        assert!(b.coasting && b.velocity_mps.is_none() && b.sigma_m == 12.75);

        r.later(100);
        r.motion();
        let a = r.m.robots().robots[0];
        assert!((a.position_m[0] - 12.55).abs() < 1e-9 && (a.position_m[1] - 3.02).abs() < 1e-9);
        assert_eq!(
            r.m.robots().robots[1].position_m,
            [0.0, 8.1],
            "no extrapolation without velocity"
        );
        r.later(300);
        r.motion();
        assert!(
            (r.m.robots().robots[0].position_m[0] - 12.85).abs() < 1e-9,
            "at most 0.3 s ahead"
        );

        r.later(100);
        r.motion();
        assert_eq!(r.m.robots().opacity, 1.0, "0.5 s old");
        r.later(100);
        r.motion();
        assert!((r.m.robots().opacity - 0.5).abs() < 1e-6, "fading");
        r.later(100);
        r.motion();
        assert_eq!(r.m.robots(), RobotsView::default(), "none drawn");

        r.robots("", 2);
        let v = r.m.robots();
        assert!(
            v.robots.is_empty() && v.opacity == 1.0,
            "perception runs, tracking nobody"
        );
    }

    #[test]
    fn robots_fade_on_link_loss_unpublish_and_hide_in_parked_states() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(5);
        r.robots(ROBOT_7, 1);
        r.later(400);
        assert_eq!(r.m.robots().opacity, 1.0);
        r.later(100);
        assert_eq!(r.m.link(), Link::Stale);
        r.later(100);
        assert!(
            (r.m.robots().opacity - 0.5).abs() < 1e-6,
            "fades from the moment the link went stale"
        );

        let mut r = Robot::connected(15);
        r.motion();
        r.robots(ROBOT_7, 1);
        r.later(50);
        r.m.set_connected(false);
        r.later(100);
        assert!((r.m.robots().opacity - 0.5).abs() < 1e-6);
        r.later(100);
        assert!(r.m.robots().robots.is_empty());
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(7, 15));
        r.motion();
        assert!(
            r.m.robots().robots.is_empty(),
            "an earlier connection's robots are not drawn"
        );

        let mut r = Robot::connected(15);
        r.motion();
        r.robots(ROBOT_7, 1);
        r.m.unpublish(wire::ROBOTS);
        r.later(100);
        assert!(
            (r.m.robots().opacity - 0.5).abs() < 1e-6,
            "an unpublished topic fades at once"
        );

        let mut r = Robot::connected(15);
        r.motion();
        r.robots(ROBOT_7, 1);
        for (drive, drawn) in [
            (1, false),
            (2, true),
            (3, true),
            (4, true),
            (5, true),
            (6, false),
            (7, false),
            (8, false),
        ] {
            r.drive(drive);
            assert_eq!(!r.m.robots().robots.is_empty(), drawn, "drive {drive}");
        }
    }

    impl Robot {
        fn fuel(&mut self, balls_20th: u8, source: u8) {
            let mut f = DashFuel::unseen(FuelSource::from_wire(source));
            f.balls_20th[70] = balls_20th;
            f.conf[70] = 255;
            self.put(wire::FUEL, "struct:DashFuel", NtValue::Raw(f.encode()));
        }

        fn fuel_shown(&self) -> Option<u8> {
            self.m.fuel().map(|f| f.balls_20th[70])
        }
    }

    #[test]
    fn fuel_is_drawn_until_it_is_old_in_every_drive_state() {
        let mut r = Robot::connected(wire::CAP_FUEL);
        assert_eq!(r.fuel_shown(), None);
        r.fuel(30, 1);
        assert_eq!(
            r.fuel_shown(),
            Some(30),
            "without any motion or drive state"
        );
        for drive in 0..=9 {
            r.drive(drive);
            assert_eq!(r.fuel_shown(), Some(30), "drive {drive}");
        }
        r.later(500);
        assert_eq!(r.fuel_shown(), Some(30), "0.5 s old");
        r.later(1);
        assert_eq!(r.fuel_shown(), None);
        r.fuel(30, 2);
        assert_eq!(r.fuel_shown(), Some(30));
        r.fuel(30, 3);
        assert_eq!(r.fuel_shown(), None, "an unknown source hides the map");
        assert_eq!(r.m.faults().count(), 0);
    }

    #[test]
    fn fuel_needs_its_capability_and_nothing_else() {
        for (caps, shown) in [(0, None), (127, None), (128, Some(9)), (255, Some(9))] {
            let mut r = Robot::connected(caps);
            r.fuel(9, 1);
            assert_eq!(r.fuel_shown(), shown, "caps {caps}");
        }
        let mut r = Robot::connected(128);
        r.fuel(9, 1);
        r.put(wire::HELLO, "int[]", hello(7, 0));
        assert_eq!(r.fuel_shown(), None);
    }

    #[test]
    fn a_malformed_fuel_value_is_dropped_with_a_fault() {
        let good = DashFuel::unseen(FuelSource::RealCameras).encode();
        let mut other_grid = good.clone();
        other_grid[1] = 68;
        for bad in [good[1..].to_vec(), other_grid] {
            let mut r = Robot::connected(128);
            r.fuel(9, 1);
            r.put(wire::FUEL, "struct:DashFuel", NtValue::Raw(bad));
            assert_eq!(r.fuel_shown(), Some(9));
            assert_eq!(r.m.notices(), [Notice::Fault(wire::FUEL.into())]);
        }
    }

    #[test]
    fn fuel_goes_with_its_topic_its_link_and_its_robot() {
        let mut r = Robot::connected(128);
        r.fuel(9, 1);
        r.m.unpublish(wire::FUEL);
        assert_eq!(r.fuel_shown(), None);
        r.fuel(9, 1);
        r.m.set_connected(false);
        assert_eq!(r.fuel_shown(), None);
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(7, 128));
        assert_eq!(r.fuel_shown(), None, "an earlier connection's map");

        r.fuel(9, 1);
        r.put(wire::HELLO, "int[]", hello(8, 128));
        assert_eq!(r.m.restarts(), 1);
        assert_eq!(r.fuel_shown(), None, "the robot before the restart sent it");
        r.fuel(4, 1);
        assert_eq!(r.fuel_shown(), Some(4));

        for (unpublished, shown) in [(false, Some(5)), (true, None)] {
            r.m.set_connected(false);
            r.m.set_connected(true);
            r.fuel(5, 1);
            assert_eq!(r.fuel_shown(), None, "waits for the hello");
            if unpublished {
                r.m.unpublish(wire::FUEL);
            }
            r.put(wire::HELLO, "int[]", hello(8, 128));
            assert_eq!(r.fuel_shown(), shown);
        }
    }

    #[test]
    fn a_repeated_fuel_map_is_the_same_arc_and_a_clone_shares_it() {
        let mut r = Robot::connected(128);
        r.fuel(9, 1);
        let first = r.m.fuel().unwrap().clone();
        r.later(400);
        r.fuel(9, 1);
        r.later(400);
        assert!(
            Arc::ptr_eq(&first, r.m.fuel().unwrap()),
            "and is fresh again"
        );
        assert!(Arc::ptr_eq(&first, r.m.clone().fuel().unwrap()));
        r.fuel(10, 1);
        assert!(!Arc::ptr_eq(&first, r.m.fuel().unwrap()));
    }

    #[test]
    fn robots_out_of_bounds_are_a_fault_and_perception_is_awaited() {
        let mut r = Robot::connected(15);
        r.motion();
        r.robots(ROBOT_7, 1);
        let nine = [ROBOT_7; 9].join(" ");
        r.robots(&nine, 2);
        assert_eq!(r.m.robots().robots.len(), 1, "the bad value is dropped");
        assert!(r.m.notices().contains(&Notice::Fault(wire::ROBOTS.into())));

        let mut r = Robot::connected(wire::CAP_ROBOTS);
        r.live_for(1900);
        assert!(!r.m.notices().contains(&Notice::PerceptionNotPublishing));
        r.live_for(100);
        assert!(r.m.notices().contains(&Notice::PerceptionNotPublishing));
        r.robots("", 1);
        assert!(!r.m.notices().contains(&Notice::PerceptionNotPublishing));
    }

    #[test]
    fn path_and_meta_pair_on_the_raw_server_timestamp() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(5);
        r.path_at(16, 100);
        assert_eq!(r.m.path_cues(), None, "no meta yet");
        r.meta(META_ROBOT_7, 100);
        let cues = r.m.path_cues().unwrap();
        assert_eq!(cues.meta.contact_robot_id(), Some(7));
        assert_eq!(cues.contact_for_us, 0);

        r.later(100);
        r.motion();
        r.meta(META_ROBOT_7, 200);
        r.path_at(4, 200);
        assert_eq!(
            r.m.path_cues().unwrap().contact_for_us,
            100 * MS,
            "meta first pairs too"
        );
        assert_eq!(rolling_len(&r.m), Some(4));

        r.later(100);
        r.motion();
        r.path_at(8, 300);
        assert_eq!(
            rolling_len(&r.m),
            Some(4),
            "the last pair is held while its meta is in a later flush"
        );
        assert_eq!(
            r.m.path_cues().unwrap().meta.contact_kind,
            ContactKind::Robot
        );
        r.later(199);
        r.motion();
        assert_eq!(rolling_len(&r.m), Some(4));
        r.later(1);
        assert_eq!(
            rolling_len(&r.m),
            Some(8),
            "after 0.2 s the path is drawn without cues"
        );
        assert_eq!(r.m.path_cues(), None);
        r.meta(META_EMPTY, 300);
        let cues = r.m.path_cues().unwrap();
        assert!(!cues.meta.has_contact() && cues.contact_for_us == 0);
        r.meta(META_STEERED, 301);
        assert_eq!(
            r.m.path_cues().unwrap().meta,
            DashPathMeta::decode(&hex(META_EMPTY)).unwrap(),
            "1 us off never pairs"
        );
    }

    #[test]
    fn every_meta_counts_for_safety_and_steps_are_counted() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(5);
        r.path_at(16, 100);
        r.meta(META_STOPPED, 100);
        r.path_at(16, 101);
        r.meta(META_EMPTY, 101);
        let cues = r.m.path_cues().unwrap();
        assert_eq!(cues.meta.safety, Safety::None);
        assert_eq!(
            cues.safety_held,
            Safety::Stopped,
            "a step-in overtaken in one flush is still seen"
        );
        assert_eq!(r.m.safety_steps(), 1);
        r.later(499);
        r.motion();
        r.path_at(16, 102);
        r.meta(META_STEERED, 102);
        assert_eq!(r.m.path_cues().unwrap().safety_held, Safety::Stopped);
        assert_eq!(r.m.safety_steps(), 2);
        r.later(1);
        assert_eq!(
            r.m.path_cues().unwrap().safety_held,
            Safety::Steered,
            "held 0.5 s"
        );
    }

    #[test]
    fn a_path_without_its_meta_for_2_s_is_a_fault() {
        let mut r = Robot::connected(15);
        r.motion();
        r.live_for(3000);
        assert!(
            !r.m.notices()
                .contains(&Notice::Fault(wire::PATH_META.into())),
            "no path, no fault"
        );
        r.path_at(16, 1);
        r.live_for(1900);
        assert!(
            !r.m.notices()
                .contains(&Notice::Fault(wire::PATH_META.into()))
        );
        r.live_for(100);
        assert!(
            r.m.notices()
                .contains(&Notice::Fault(wire::PATH_META.into()))
        );
        r.meta(META_EMPTY, 2);
        assert!(
            !r.m.notices()
                .contains(&Notice::Fault(wire::PATH_META.into()))
        );
    }

    #[test]
    fn the_contact_robot_is_flagged_only_from_the_meta_of_its_timestamp() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(5);
        r.robots(&format!("{ROBOT_7} {ROBOT_12}"), 100);
        r.meta(META_ROBOT_7, 100);
        let v = r.m.robots();
        assert_eq!(v.robots[0].contact, Some(ContactKind::Robot));
        assert_eq!(v.robots[1].contact, None);
        r.robots(ROBOT_7, 200);
        r.meta(META_ROBOT_7, 201);
        assert_eq!(
            r.m.robots().robots[0].contact,
            None,
            "no other pairing is allowed"
        );
    }

    #[test]
    fn the_fsd_value_is_shown_held_and_awaited() {
        let mut r = Robot::connected(CAP_FSD | wire::CAP_FSD_CMD);
        r.motion();
        r.drive(3);
        assert_eq!(r.m.fsd(), None, "hidden until a value arrives");
        r.live_for(2000);
        assert!(r.m.notices().contains(&Notice::Fault(wire::FSD.into())));
        r.fsd("12 9C DC 05 58 02 00 80 00", 5);
        r.drive_at(5, 5);
        let f = r.m.fsd().unwrap();
        assert_eq!(
            (f.status, f.trip, f.stance, f.ended, f.live),
            (
                FsdStatus::Arrived,
                Trip::Errand,
                -100,
                EndReason::None,
                true
            )
        );
        assert_eq!(
            f.target.map(|t| (t.x_m, t.y_m, t.heading_rad)),
            Some((15.0, 6.0, None))
        );
        assert_eq!(r.m.notices(), []);
        r.later(500);
        assert!(!r.m.fsd().unwrap().live, "read-only and dimmed while stale");
        r.m.set_connected(false);
        assert_eq!(r.m.fsd().unwrap().status, FsdStatus::Arrived, "held");

        let mut r = Robot::connected(wire::CAP_FSD_CMD);
        r.fsd("00 00 00 00 00 00 00 80 00", 1);
        assert_eq!(r.m.fsd(), None, "bit 2 without bit 0 is ignored");
        assert!(r.m.notices().contains(&Notice::FsdCmdWithoutFsd));

        let mut r = Robot::connected(15);
        r.drive_at(5, 1);
        r.fsd("F4 7F 00 00 00 00 10 27 FF", 1);
        let n = r.m.notices();
        assert!(n.contains(&Notice::UnknownFsdStatus(4)) && n.contains(&Notice::UnknownTrip(15)));
        assert!(n.contains(&Notice::FsdValueClamped));
        assert!(
            !n.contains(&Notice::Fault(wire::FSD.into())),
            "a later minor's values are not a fault"
        );
    }

    #[test]
    fn fsd_combinations_are_checked_against_the_state_of_the_same_timestamp() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive_at(5, 1);
        r.fsd("21 3C D8 04 31 01 23 06 00", 1);
        r.fsd("22 3C D8 04 31 01 23 06 05", 2);
        r.later(50);
        r.drive_at(3, 2);
        r.later(100);
        assert_eq!(
            r.m.notices(),
            [],
            "arrived and stopped: HUMAN with the same timestamp"
        );
        r.fsd("00 3C 00 00 00 00 00 80 05", 3);
        r.later(100);
        assert_eq!(r.m.notices(), []);

        r.fsd("01 00 00 00 00 00 00 80 00", 4);
        r.later(99);
        assert_eq!(r.m.notices(), [], "waiting for a state of its timestamp");
        r.later(1);
        assert_eq!(
            r.m.notices(),
            [Notice::Fault(wire::FSD.into())],
            "DRIVING outside FSD, checked against the newest drive"
        );
        assert_eq!(
            r.m.fsd().unwrap().status,
            FsdStatus::Driving,
            "still drawn as received"
        );
    }

    #[test]
    fn a_drive_change_out_of_fsd_takes_the_reason_of_its_timestamp() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive_at(3, 1);
        r.fsd("00 00 00 00 00 00 00 80 03", 1);
        assert_eq!(
            r.m.fsd_end(),
            None,
            "an ended seen at subscribe time is history only"
        );
        assert_eq!(r.m.fsd().unwrap().ended, EndReason::NoRoute);

        r.drive_at(5, 2);
        r.fsd("01 D8 00 00 00 00 00 80 00", 2);
        r.drive_at(3, 3);
        assert_eq!(r.m.fsd_end(), None, "waiting for its /dash/fsd");
        r.later(50);
        r.fsd("00 D8 00 00 00 00 00 80 01", 3);
        let end = r.m.fsd_end().unwrap();
        assert_eq!(
            (end.seq, end.reason, end.cue()),
            (1, Some(EndReason::DriverTakeover), EndCue::FallingChime)
        );

        r.drive_at(5, 4);
        r.fsd("01 D8 00 00 00 00 00 80 00", 4);
        r.fsd("00 D8 00 00 00 00 00 80 01", 5);
        r.drive_at(3, 5);
        let end = r.m.fsd_end().unwrap();
        assert_eq!(
            (end.seq, end.reason),
            (2, Some(EndReason::DriverTakeover)),
            "two takeovers in a row"
        );

        r.drive_at(5, 6);
        r.fsd("01 00 00 00 00 00 00 80 00", 6);
        r.drive_at(7, 7);
        r.later(99);
        r.m.step(r.now);
        assert_eq!(r.m.fsd_end().unwrap().seq, 2);
        r.later(1);
        let end = r.m.fsd_end().unwrap();
        assert_eq!(
            (end.seq, end.to, end.reason, end.cue()),
            (3, DriveState::Fault, None, EndCue::FallingChime),
            "reason unknown"
        );

        r.drive_at(5, 8);
        r.fsd("00 00 00 00 00 00 00 80 07", 9);
        r.drive_at(3, 9);
        assert_eq!(r.m.fsd_end().unwrap().cue(), EndCue::FallingChimeUrgent);
        r.drive_at(5, 10);
        r.fsd("00 00 00 00 00 00 00 80 06", 11);
        r.drive_at(1, 11);
        assert_eq!(
            r.m.fsd_end().unwrap().cue(),
            EndCue::Nothing,
            "DISABLED: the drive state covers it"
        );

        r.drive_at(5, 12);
        r.m.set_connected(false);
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(7, 15));
        r.drive_at(3, 13);
        assert_eq!(
            r.m.fsd_end().unwrap().seq,
            5,
            "a change across a reconnect was not observed"
        );
    }

    #[test]
    fn a_restart_drops_the_1_1_values() {
        let mut r = Robot::connected(15);
        r.motion();
        r.drive(3);
        r.robots(ROBOT_7, 1);
        r.fsd("00 00 00 00 00 00 00 80 00", 1);
        r.path_at(16, 1);
        r.meta(META_EMPTY, 1);
        r.m.set_connected(false);
        r.m.set_connected(true);
        r.put(wire::HELLO, "int[]", hello(8, 15));
        r.motion();
        assert!(
            r.m.robots_value().is_none() && r.m.fsd_value().is_none() && r.m.path_meta().is_none()
        );
    }

    #[test]
    fn options_are_kept_but_not_live_after_link_loss() {
        let mut r = Robot::connected(0);
        r.put(
            wire::AUTO_OPTIONS,
            "string[]",
            NtValue::StringArray(vec!["A".into()]),
        );
        assert!(r.m.auto_live());
        r.m.set_connected(false);
        assert!(!r.m.auto_live());
        assert_eq!(r.m.auto_options().unwrap(), ["A"]);
    }

    const REFUSING: i64 = wire::CAP_FSD | wire::CAP_REFUSALS;

    impl Robot {
        fn refused(&mut self, seq: u8, reason: u8, source: u8, server_us: i64) {
            self.put_at(
                wire::FSD_REFUSAL,
                "struct:DashFsdRefusal",
                NtValue::Raw(vec![seq, reason, source]),
                server_us,
            );
        }

        fn shown(&self) -> Option<(u32, AckResult, RefusalSource)> {
            self.m.fsd_refusal().map(|r| (r.seq, r.reason, r.source))
        }

        fn reconnect(&mut self, boot_id: i64, subscribed_us: i64) {
            self.m.set_connected(false);
            self.later(100);
            self.m.set_connected(true);
            self.m.set_subscribed_at(subscribed_us);
            self.put(wire::HELLO, "int[]", hello(boot_id, REFUSING));
        }
    }

    #[test]
    fn a_refusal_decodes_from_the_golden_bytes() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(0);
        r.put_at(
            wire::FSD_REFUSAL,
            "struct:DashFsdRefusal",
            NtValue::Raw(vec![0x03, 0x06, 0x00]),
            10,
        );
        assert_eq!(
            r.shown(),
            Some((1, AckResult::EngageRefused, RefusalSource::Driver))
        );
        r.put_at(
            wire::FSD_REFUSAL,
            "struct:DashFsdRefusal",
            NtValue::Raw(vec![0x00, 0x01, 0x01]),
            20,
        );
        assert_eq!(
            r.shown(),
            Some((2, AckResult::NotAllowed, RefusalSource::Command))
        );
        r.put_at(
            wire::FSD_REFUSAL,
            "struct:DashFsdRefusal",
            NtValue::Raw(vec![1, 6]),
            30,
        );
        assert_eq!(r.shown().map(|s| s.0), Some(2));
        assert!(r.m.faults().any(|f| f == wire::FSD_REFUSAL));
    }

    #[test]
    fn refusals_are_read_only_with_the_capability() {
        let mut r = Robot::connected(CAP_FSD | wire::CAP_FSD_CMD);
        r.m.set_subscribed_at(0);
        r.refused(1, 6, 0, 10);
        assert_eq!(r.shown(), None, "REFUSALS clear: the topic is ignored");
        assert_eq!(r.m.notices(), []);

        let mut r = Robot::connected(wire::CAP_REFUSALS);
        r.m.set_subscribed_at(0);
        r.refused(1, 6, 0, 10);
        assert_eq!(r.shown(), None, "REFUSALS without FSD is ignored");
        assert!(!r.m.caps().refusals);
        assert!(r.m.notices().contains(&Notice::RefusalsWithoutFsd));

        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(0);
        r.refused(1, 6, 0, 10);
        assert!(r.shown().is_some());
        assert_eq!(r.m.notices(), [], "a refusal is not a fault");
    }

    #[test]
    fn a_1_1_robot_is_unaffected() {
        let mut m = DashModel::new();
        m.step(1_000_000);
        m.set_connected(true);
        m.set_subscribed_at(0);
        m.ingest(
            wire::HELLO,
            "int[]",
            &NtValue::IntArray(vec![1, 1, 2027, 0, 7, 15]),
            1_000_000,
        );
        let h = *m.hello().unwrap();
        assert_eq!((h.core_minor, h.caps), (1, 15));
        assert!(m.caps().fsd_cmd && m.caps().path_meta && !m.caps().refusals);
        m.ingest_at(
            wire::FSD_REFUSAL,
            "struct:DashFsdRefusal",
            &NtValue::Raw(vec![1, 6, 0]),
            1_000_000,
            10,
        );
        assert_eq!(m.fsd_refusal(), None);
        m.ingest(
            wire::HELLO,
            "int[]",
            &NtValue::IntArray(vec![1, 2, 2027, 0, 7, 31]),
            1_000_000,
        );
        assert_eq!(m.hello().unwrap().core_minor, 2, "a 1.2 hello is accepted");
        assert!(m.caps().refusals);
    }

    #[test]
    fn each_new_seq_is_one_new_refusal_and_wraps_from_255() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(0);
        r.refused(254, 6, 0, 10);
        r.refused(255, 6, 0, 20);
        assert_eq!(r.shown().map(|s| s.0), Some(2));
        r.refused(0, 1, 0, 30);
        assert_eq!(
            r.shown(),
            Some((3, AckResult::NotAllowed, RefusalSource::Driver)),
            "255 then 0 is new"
        );
        r.refused(0, 1, 0, 40);
        assert_eq!(
            r.shown().map(|s| s.0),
            Some(3),
            "the baseline seq is not new"
        );
        r.refused(1, 6, 0, 50);
        r.refused(2, 6, 1, 50);
        assert_eq!(
            r.shown(),
            Some((5, AckResult::EngageRefused, RefusalSource::Command)),
            "two in one loop are two refusals"
        );
    }

    #[test]
    fn values_older_than_the_subscription_are_history() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(1_000);
        r.refused(4, 6, 1, 500);
        assert_eq!(r.shown(), None, "the current value NT sends on subscribe");
        r.refused(4, 6, 1, 1_500);
        assert_eq!(r.shown(), None, "same seq as the history baseline");
        r.refused(5, 6, 0, 1_600);
        assert_eq!(r.shown().map(|s| s.0), Some(1));
    }

    #[test]
    fn a_reconnect_never_replays_the_last_refusal() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(1_000);
        r.refused(4, 6, 0, 2_000);
        assert_eq!(r.shown().map(|s| s.0), Some(1));
        r.reconnect(7, 9_000);
        r.refused(4, 6, 0, 2_000);
        assert_eq!(
            r.shown().map(|s| s.0),
            Some(1),
            "history on the new connection"
        );
        r.refused(5, 6, 0, 9_500);
        assert_eq!(r.shown().map(|s| s.0), Some(2));
    }

    #[test]
    fn without_a_subscribe_time_values_from_before_the_connection_are_history() {
        let mut r = Robot::connected(REFUSING);
        r.m.ingest_at(
            wire::FSD_REFUSAL,
            "struct:DashFsdRefusal",
            &NtValue::Raw(vec![4, 6, 0]),
            r.now - 1,
            1,
        );
        assert_eq!(r.shown(), None);
        r.refused(5, 6, 0, 2);
        assert_eq!(r.shown().map(|s| s.0), Some(1));
    }

    #[test]
    fn a_robot_restart_clears_the_baseline() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(0);
        r.refused(1, 6, 0, 10);
        assert_eq!(r.shown().map(|s| s.0), Some(1));
        r.put(wire::HELLO, "int[]", hello(8, REFUSING));
        r.refused(1, 6, 0, 20);
        assert_eq!(
            r.shown().map(|s| s.0),
            Some(2),
            "a new boot's first refusal repeats the old seq and is still new"
        );

        r.reconnect(9, 5_000);
        r.refused(2, 6, 0, 5_100);
        assert_eq!(r.shown().map(|s| s.0), Some(3));
        r.reconnect(10, 100);
        r.refused(2, 6, 0, 200);
        assert_eq!(
            r.shown().map(|s| s.0),
            Some(4),
            "after a reboot and reconnect the same seq is new"
        );
    }

    #[test]
    fn an_unknown_source_is_kept_with_a_notice() {
        let mut r = Robot::connected(REFUSING);
        r.m.set_subscribed_at(0);
        r.refused(1, 42, 9, 10);
        assert_eq!(
            r.shown(),
            Some((1, AckResult::Other(42), RefusalSource::Unknown(9)))
        );
        assert!(r.m.notices().contains(&Notice::UnknownRefusalSource(9)));
        assert_eq!(
            Notice::UnknownRefusalSource(9).text(),
            "Unknown refusal source 9"
        );
        r.refused(2, 6, 0, 20);
        assert_eq!(r.m.notices(), []);
    }

    #[test]
    fn nothing_changes_by_time_alone_once_settled() {
        let shown = |m: &DashModel| {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                m.fuel(),
                m.link(),
                m.robot(),
                m.clock_view(),
                m.robots(),
                m.path_shown(),
                m.fsd(),
                m.notices()
            )
        };
        for (lost, running) in [(false, 0), (true, 0), (false, 1), (true, 1)] {
            for drive in 0..=8 {
                let mut r = Robot::connected(15 | wire::CAP_FUEL);
                r.drive(drive);
                r.fuel(9, 1);
                r.put(
                    wire::CLOCK,
                    "struct:DashClock",
                    NtValue::Raw(vec![2, running, 0x87, 0]),
                );
                r.motion();
                r.path(16);
                r.m.set_connected(!lost);
                r.later(3_000);
                if running == 1 {
                    assert!(r.m.counting_down());
                    r.later(140_000);
                }
                assert!(!r.m.counting_down());
                let settled = shown(&r.m);
                r.later(3_600_000);
                assert_eq!(shown(&r.m), settled, "drive {drive}, lost {lost}, running {running}");
            }
        }
    }
}
