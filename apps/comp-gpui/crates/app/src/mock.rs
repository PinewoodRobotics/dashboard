//! The values the screens show, as a plain struct: filled by `nt_source` from
//! a robot, by `demo`, or frozen for a fixture. Screens only read these
//! fields and write the user-facing settings back.

use std::time::Instant;

use dash_core::autos::Pose;
use dash_core::drive_state::{Drive, DriveAdapter};
use dash_core::match_model::{
    Aim, CONTROL_KEY, Clock, Header, Hub, LANE_KEY, MatchEvent, Phase,
};
use dash_core::nt;
use dash_core::request_state::{RequestTopics, Value};
pub use dash_core::settings::{ConnectionSettings, VisualSettings};

use crate::demo::Moment;
use crate::match_feed::MatchFeed;
use crate::nt_source::NtLink;

/// `/matchhud/state/*` as the robot publishes it (MatchStatusCalculator.java),
/// less the pose ([`RobotPose`]) and auto-align ([`AutoAlign`]) keys.
#[derive(Clone, Debug)]
pub struct MatchState {
    pub seq: i64,
    pub robot_time_us: i64,
    /// The robot's own `connected` key (FMS/DS link), not the NT connection.
    pub robot_connected: bool,
    pub enabled: bool,
    pub autonomous: bool,
    pub game_specific_message: String,
    pub is_shooting: bool,
    pub phase: Phase,
    pub hub: Hub,
    pub header: Header,
    pub aim: Aim,
    pub is_red_alliance: Option<bool>,
    pub total_time_remaining_s: f64,
    pub period_time_remaining_s: f64,
    pub shift_time_remaining_s: f64,
    pub shift_time_with_buffer_s: f64,
    pub buffer_remaining_s: f64,
    pub show_shift_indicator: bool,
    pub show_buffer: bool,
    /// The robot publishes the table at all (false: the No Robot Data fixture).
    pub published: bool,
    pub control_word: Option<i64>,
}

impl MatchState {
    /// The `/matchhud/state` values the HUD model reads, keyed as published.
    pub fn topics(&self) -> Vec<(&'static str, Value)> {
        if !self.published {
            return Vec::new();
        }
        let mut out = vec![
            ("seq", Value::Int(self.seq)),
            ("robot_time_us", Value::Int(self.robot_time_us)),
            ("connected", Value::Bool(self.robot_connected)),
            ("enabled", Value::Bool(self.enabled)),
            ("autonomous", Value::Bool(self.autonomous)),
            (
                "game_specific_message",
                Value::String(self.game_specific_message.clone()),
            ),
            ("match_phase", self.phase.to_value()),
            ("hub_status", self.hub.to_value()),
            ("header_color", self.header.to_value()),
            ("aim_mode", self.aim.to_value()),
            (
                "total_time_remaining_s",
                Value::Double(self.total_time_remaining_s),
            ),
            (
                "period_time_remaining_s",
                Value::Double(self.period_time_remaining_s),
            ),
            (
                "shift_time_remaining_s",
                Value::Double(self.shift_time_remaining_s),
            ),
            (
                "shift_time_with_buffer_s",
                Value::Double(self.shift_time_with_buffer_s),
            ),
            ("buffer_remaining_s", Value::Double(self.buffer_remaining_s)),
            ("is_shooting", Value::Bool(self.is_shooting)),
            (
                "show_shift_indicator",
                Value::Bool(self.show_shift_indicator),
            ),
            ("show_buffer", Value::Bool(self.show_buffer)),
        ];
        if let Some(red) = self.is_red_alliance {
            out.push(("is_red_alliance", Value::Bool(red)));
        }
        if let Some(word) = self.control_word {
            out.push((CONTROL_KEY, Value::Int(word)));
        }
        out
    }
}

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

/// `/matchhud/state/robot_pose_*` and `robot_heading_rad` (HUD minimap).
#[derive(Clone, Debug, PartialEq)]
pub struct RobotPose {
    pub x_m: f64,
    pub y_m: f64,
    pub heading_rad: f64,
    pub valid: bool,
}

impl RobotPose {
    /// hud_base.json.
    pub fn seed() -> Self {
        Self {
            x_m: 4.2,
            y_m: 2.6,
            heading_rad: 0.6,
            valid: true,
        }
    }
}

/// `/matchhud/state/auto_align_*`, `driver_override`, `camera_topic`
/// (HUD CameraOverlay).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoAlign {
    pub active: bool,
    pub distance_m: f64,
    pub ready: bool,
    pub driver_override: bool,
    /// Optional: the FIR robot never publishes it.
    pub camera_topic: Option<String>,
}

impl AutoAlign {
    /// hud_base.json.
    pub fn seed() -> Self {
        Self {
            active: false,
            distance_m: 0.0,
            ready: false,
            driver_override: false,
            camera_topic: None,
        }
    }
}

/// The three joint topics. `None` is a topic
/// that has not arrived, which the UI shows as a manual fallback.
#[derive(Clone, Debug, PartialEq)]
pub struct Joints {
    /// /AdvantageKit/RealOutputs/IntakeSubsystem/WristPosition
    pub wrist: Option<f64>,
    /// /AdvantageKit/RealOutputs/Turret/PositionRot
    pub turret_rot: Option<f64>,
    /// /AdvantageKit/RealOutputs/Climber/CurrentHeightMeters
    pub climber_height_m: Option<f64>,
}

impl Joints {
    /// touch_base.json: turret and wrist live, climber on manual fallback.
    pub fn seed() -> Self {
        Self {
            wrist: Some(0.0),
            turret_rot: Some(0.0),
            climber_height_m: None,
        }
    }
}

/// /AdvantageKit/RealOutputs/SwerveSubsystem/AdjustingVelocity, the raw
/// signal behind the lane toast.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneSignal {
    pub adjusting_velocity: Option<bool>,
}

impl LaneSignal {
    /// hud_base.json.
    pub fn seed() -> Self {
        Self {
            adjusting_velocity: Some(false),
        }
    }
}

/// /AdvantageKit/RealOutputs/PathPlanner/* as the robot reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct PathPlannerTopics {
    pub current_selected_auto: Option<String>,
    pub selected_auto_valid: Option<bool>,
    /// ValidNames/Autos.
    pub valid_autos: Option<Vec<String>>,
    /// Optional: only robot code with the README snippet publishes it.
    pub deploy_hash: Option<String>,
}

impl PathPlannerTopics {
    /// touch_m6_base.json.
    pub fn seed() -> Self {
        Self {
            current_selected_auto: Some("Ball Shooter Left".into()),
            selected_auto_valid: Some(true),
            valid_autos: Some(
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
                .collect(),
            ),
            deploy_hash: None,
        }
    }
}

/// One Request/State pair: what the dashboard last published and what the
/// robot echoes (see `dash_core::request_state`).
#[derive(Clone, Debug, PartialEq)]
pub struct RequestEcho<T> {
    pub topics: RequestTopics,
    pub request: Option<T>,
    pub state: Option<T>,
}

/// <shared>/PathPlanner/SelectedPath Request/State (Auto tab).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoSelection {
    pub link: RequestEcho<String>,
    /// The dashboard's persisted choice: "" mirrors the robot, "NONE" is No Auto.
    pub stored: String,
}

impl AutoSelection {
    /// touch_m6_base.json.
    pub fn seed() -> Self {
        Self {
            link: RequestEcho {
                topics: RequestTopics::new("Shared", "PathPlanner/SelectedPath"),
                request: None,
                state: Some("Ball Shooter Left".into()),
            },
            stored: "Ball Shooter Left".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MockData {
    pub nt_connected: bool,
    pub matchs: MatchState,
    /// The HUD's match model, fed from `matchs`, `pose` and `lane`.
    pub match_feed: MatchFeed,
    /// Who drives the robot and where it is, for the 3D view and the warnings.
    pub drive: Drive,
    pub drive_adapter: DriveAdapter,
    pub connection: ConnectionSettings,
    pub visual: VisualSettings,
    /// The NT client's diagnostics (Settings tab); seeded in mock mode.
    pub nt: nt::Diagnostics,
    pub autos: Vec<String>,
    pub pose: RobotPose,
    pub align: AutoAlign,
    pub joints: Joints,
    pub lane: LaneSignal,
    pub pathplanner: PathPlannerTopics,
    pub auto_selection: AutoSelection,
    pub demo_started: Instant,
    pub demo: bool,
    pub demo_at: Moment,
    /// The live connection (`--nt-host` / `--nt-port`): the services talk to
    /// the robot through it instead of the mock link, and the mock robot
    /// does not answer requests.
    pub nt_link: Option<NtLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Demo,
    PreMatch,
    Autonomous,
    Transition,
    ShiftActive,
    ShiftWarning,
    ShiftInactive,
    Endgame,
    PostMatch,
    NtDisconnected,
    LaneToast,
    NoData,
    Stale,
    AutoAlign,
    AutoAlignReady,
    AutoGap,
    Disabled,
    Estop,
}

impl Scenario {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim_start_matches("hud_") {
            "demo" => Self::Demo,
            "pre_match" => Self::PreMatch,
            "autonomous" => Self::Autonomous,
            "transition" => Self::Transition,
            "shift_active" => Self::ShiftActive,
            "shift_warning" => Self::ShiftWarning,
            "shift_inactive" => Self::ShiftInactive,
            "endgame" => Self::Endgame,
            "post_match" => Self::PostMatch,
            "nt_disconnected" => Self::NtDisconnected,
            "lane_toast" => Self::LaneToast,
            "no_data" => Self::NoData,
            "stale" => Self::Stale,
            "auto_align" => Self::AutoAlign,
            "auto_align_ready" => Self::AutoAlignReady,
            "auto_gap" => Self::AutoGap,
            "disabled" => Self::Disabled,
            "estop" => Self::Estop,
            _ => return None,
        })
    }
}

impl MatchState {
    /// hud_base.json.
    pub fn seed() -> Self {
        Self {
            seq: 4242,
            robot_time_us: 100_000_000,
            robot_connected: true,
            enabled: true,
            autonomous: false,
            game_specific_message: "B".into(),
            is_shooting: false,
            phase: Phase::PreMatch,
            hub: Hub::None,
            header: Header::Hidden,
            aim: Aim::ShooterDisabled,
            is_red_alliance: Some(false),
            total_time_remaining_s: 0.0,
            period_time_remaining_s: 0.0,
            shift_time_remaining_s: 0.0,
            shift_time_with_buffer_s: 0.0,
            buffer_remaining_s: 0.0,
            show_shift_indicator: false,
            show_buffer: false,
            published: true,
            control_word: None,
        }
    }
}

impl MockData {
    pub fn new(scenario: Scenario) -> Self {
        let now = Instant::now();
        let mut data = Self {
            nt_connected: true,
            matchs: MatchState::seed(),
            match_feed: MatchFeed::new(if scenario == Scenario::Demo {
                Clock::new()
            } else {
                Clock::frozen(10_000_000)
            }),
            drive: Drive::default(),
            drive_adapter: DriveAdapter::default(),
            connection: ConnectionSettings::default(),
            visual: VisualSettings::default(),
            nt: seed_diagnostics(),
            autos: [
                "Center 3 Note",
                "Amp Side 4 Piece",
                "Source Sweep",
                "Leave Only",
                "Do Nothing",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            pose: RobotPose::seed(),
            align: AutoAlign::seed(),
            joints: Joints::seed(),
            lane: LaneSignal::seed(),
            pathplanner: PathPlannerTopics::seed(),
            auto_selection: AutoSelection::seed(),
            demo_started: now,
            demo: scenario == Scenario::Demo,
            demo_at: Moment::after(0.0),
            nt_link: None,
        };
        data.apply(scenario);
        data
    }

    fn apply(&mut self, scenario: Scenario) {
        let m = &mut self.matchs;
        let shift_active = |m: &mut MatchState| {
            m.phase = Phase::Shift1;
            m.hub = Hub::Active;
            m.header = Header::Green;
            m.aim = Aim::GpsAuto;
            m.total_time_remaining_s = 110.42;
            m.period_time_remaining_s = 15.42;
            m.shift_time_remaining_s = 15.42;
            m.shift_time_with_buffer_s = 18.42;
            m.show_shift_indicator = true;
        };
        match scenario {
            Scenario::Demo => {
                self.demo_tick();
                return;
            }
            Scenario::PreMatch | Scenario::PostMatch => {
                m.phase = if scenario == Scenario::PreMatch {
                    Phase::PreMatch
                } else {
                    Phase::PostMatch
                };
                m.enabled = false;
            }
            Scenario::Autonomous | Scenario::AutoGap => {
                m.enabled = scenario == Scenario::Autonomous;
                m.autonomous = true;
                m.phase = Phase::Autonomous;
                m.hub = Hub::Both;
                m.header = Header::Purple;
                m.aim = Aim::GpsAuto;
                m.total_time_remaining_s = 147.53;
                m.period_time_remaining_s = 7.53;
                m.show_shift_indicator = true;
            }
            Scenario::Transition => {
                m.phase = Phase::Transition;
                m.hub = Hub::Both;
                m.header = Header::Green;
                m.aim = Aim::ManualAiming;
                m.total_time_remaining_s = 134.81;
                m.period_time_remaining_s = 4.81;
                m.shift_time_remaining_s = 4.81;
                m.shift_time_with_buffer_s = 4.81;
                m.show_shift_indicator = true;
            }
            Scenario::ShiftActive | Scenario::Stale => shift_active(m),
            Scenario::NoData => m.published = false,
            Scenario::ShiftWarning => {
                m.phase = Phase::Shift2;
                m.hub = Hub::Warning;
                m.header = Header::Yellow;
                m.aim = Aim::GpsAuto;
                m.total_time_remaining_s = 83.74;
                m.period_time_remaining_s = 23.74;
                m.shift_time_remaining_s = 23.74;
                m.shift_time_with_buffer_s = 23.74;
                m.buffer_remaining_s = 1.74;
                m.show_shift_indicator = true;
                m.show_buffer = true;
            }
            Scenario::ShiftInactive => {
                m.phase = Phase::Shift2;
                m.hub = Hub::Inactive;
                m.total_time_remaining_s = 72.05;
                m.period_time_remaining_s = 12.05;
                m.shift_time_remaining_s = 12.05;
                m.shift_time_with_buffer_s = 12.05;
                m.show_shift_indicator = true;
            }
            Scenario::Endgame => {
                m.phase = Phase::Endgame;
                m.hub = Hub::Both;
                m.header = Header::Green;
                m.aim = Aim::ManualAiming;
                m.total_time_remaining_s = 21.37;
                m.period_time_remaining_s = 21.37;
            }
            Scenario::AutoAlign | Scenario::AutoAlignReady => {
                shift_active(m);
                let ready = scenario == Scenario::AutoAlignReady;
                self.align.active = true;
                self.align.ready = ready;
                self.align.distance_m = if ready { 0.42 } else { 1.26 };
            }
            Scenario::NtDisconnected => {
                shift_active(m);
                self.nt = lost_diagnostics(&self.nt);
            }
            Scenario::LaneToast => shift_active(m),
            Scenario::Disabled | Scenario::Estop => {
                shift_active(m);
                m.enabled = false;
                m.control_word = Some(if scenario == Scenario::Estop { 0x38 } else { 0x30 });
            }
        }
        self.sync_match();
        // The Godot fixtures' nt_link / nt_steps / match.advance_s, in order.
        match scenario {
            Scenario::NtDisconnected => {
                self.nt_connected = false;
                self.sync_match();
            }
            Scenario::LaneToast => {
                self.lane.adjusting_velocity = Some(true);
                self.sync_match();
                self.match_feed.clock.advance_s(0.6);
                self.match_feed.step();
            }
            Scenario::Stale => {
                self.match_feed.clock.advance_s(1.5);
                self.match_feed.step();
                self.refresh_drive();
            }
            _ => {}
        }
    }

    /// The Settings tab's Reconnect: drops the socket and dials again now,
    /// resetting the backoff. The mock client only counts the press.
    pub fn request_reconnect(&mut self) {
        match &self.nt_link {
            Some(nt) => nt.borrow().reconnect(),
            None => self.nt.manual_reconnects += 1,
        }
    }

    /// Delivers the match topics to the HUD model as NT would, then steps it.
    pub fn sync_match(&mut self) -> Vec<MatchEvent> {
        let feed = &mut self.match_feed;
        let mut events: Vec<MatchEvent> = feed.set_link(self.nt_connected).into_iter().collect();
        let mut topics = self.matchs.topics();
        if self.matchs.published {
            topics.push(("robot_pose_valid", Value::Bool(self.pose.valid)));
        }
        if let Some(v) = self.lane.adjusting_velocity {
            topics.push((LANE_KEY, Value::Bool(v)));
        }
        events.extend(feed.publish(topics));
        events.extend(feed.step());
        self.refresh_drive();
        events
    }

    pub fn refresh_drive(&mut self) -> bool {
        let p = &self.pose;
        let pose = p.valid.then(|| Pose::new(p.x_m, p.y_m, p.heading_rad));
        let feed = &self.match_feed;
        let drive = if self.demo {
            self.demo_at.drive()
        } else {
            self.drive_adapter.update(&feed.model, pose, feed.now_us())
        };
        std::mem::replace(&mut self.drive, drive) != drive
    }

    /// Moves the demo on to now. Returns whether the match model raised an event or who drives
    /// changed; the HUD redraws every frame regardless.
    pub fn demo_tick(&mut self) -> bool {
        if !self.demo {
            return false;
        }
        let at = Moment::after(self.demo_started.elapsed().as_secs_f64());
        let seq = self.matchs.seq + 1;
        self.matchs = at.match_state();
        self.matchs.seq = seq;
        self.align = at.align();
        self.lane = at.lane();
        self.demo_at = at;
        if let Some(pose) = at.drive().pose {
            self.pose = RobotPose {
                x_m: pose.x,
                y_m: pose.y,
                heading_rad: pose.heading,
                valid: true,
            };
        }
        let state = self.drive.state;
        !self.sync_match().is_empty() || self.drive.state != state
    }
}

#[cfg(test)]
mod tests {
    use dash_core::drive_state::DriveState;

    use super::*;

    #[test]
    fn fixtures_say_who_drives() {
        for (scenario, state) in [
            (Scenario::PreMatch, Some(DriveState::Parked)),
            (Scenario::Autonomous, Some(DriveState::Auto)),
            (Scenario::AutoGap, Some(DriveState::Hold)),
            (Scenario::ShiftActive, Some(DriveState::Human)),
            (Scenario::Disabled, Some(DriveState::Fault)),
            (Scenario::Estop, Some(DriveState::Estop)),
            (Scenario::NtDisconnected, Some(DriveState::Human)),
            (Scenario::Stale, Some(DriveState::Human)),
            (Scenario::PostMatch, Some(DriveState::Parked)),
            (Scenario::NoData, None),
        ] {
            let data = MockData::new(scenario);
            assert_eq!(data.drive.state, state, "{scenario:?}");
            let held = matches!(scenario, Scenario::NtDisconnected | Scenario::Stale);
            assert_eq!(data.drive.pose_is_live, state.is_some() && !held, "{scenario:?}");
        }
    }

    #[test]
    fn the_demo_tells_whenever_who_drives_changes() {
        let mut data = MockData::new(Scenario::Demo);
        let start = Instant::now();
        let mut changes = 0;
        for i in 0..(crate::demo::LAP_S / 0.02) as u32 {
            data.demo_started = start - std::time::Duration::from_secs_f64(f64::from(i) * 0.02);
            let before = data.drive.state;
            let told = data.demo_tick();
            if data.drive.state != before {
                changes += 1;
                assert!(told, "{before:?} to {:?} unannounced", data.drive.state);
            }
        }
        assert!(changes >= 8, "{changes}");
    }
}
