//! The `dash/1.3` wire format: topic names, NT types, struct layouts and their decoders, the
//! hello array and the command and ack arrays (`.specs/robot-telemetry.md`, sections 4, 10, 11).

pub const CORE_MAJOR: i64 = 1;
pub const CORE_MINOR: i64 = 3;

pub const PREFIX: &str = "/dash/";
pub const HELLO: &str = "/dash/hello";
pub const STATE: &str = "/dash/state";
pub const CLOCK: &str = "/dash/clock";
pub const MOTION: &str = "/dash/motion";
pub const PATH: &str = "/dash/path";
pub const PATH_META: &str = "/dash/path/meta";
pub const ROBOTS: &str = "/dash/robots";
pub const FUEL: &str = "/dash/game/fuel";
pub const FSD: &str = "/dash/fsd";
pub const FSD_REFUSAL: &str = "/dash/fsd/refusal";
pub const AUTO_OPTIONS: &str = "/dash/auto/options";
pub const AUTO_SELECTED: &str = "/dash/auto/selected";
pub const ACK: &str = "/dash/ack";
pub const CMD: &str = "/dash/cmd";
pub const SCHEMA_PREFIX: &str = "/.schema/struct:Dash";

pub const CMD_TYPE: &str = "string[]";
pub const AUTO_SELECT: &str = "auto.select";
pub const FSD_GOTO: &str = "fsd.goto";
pub const FSD_CLEAR: &str = "fsd.clear";
pub const FSD_STANCE: &str = "fsd.stance";
pub const FSD_ENGAGE: &str = "fsd.engage";
pub const FSD_CANCEL: &str = "fsd.cancel";

pub const CAP_FSD: i64 = 1;
pub const CAP_ROBOTS: i64 = 2;
pub const CAP_FSD_CMD: i64 = 4;
pub const CAP_PATH_META: i64 = 8;
pub const CAP_REFUSALS: i64 = 16;
pub const CAP_FSD_ENGAGE: i64 = 32;
pub const CAP_FSD_CANCEL: i64 = 64;
pub const CAP_FUEL: i64 = 128;
pub const NO_CLOCK: u16 = 65535;
pub const MAX_ROBOTS: usize = 8;
pub const NO_HEADING_MRAD: i16 = -32768;
pub const HEADING_MRAD_MAX: i16 = 3142;
pub const OFFENSE_MAX: i8 = 100;
const NO_VELOCITY: i8 = -128;
const NO_ROBOT_HEADING: i8 = -128;
const SATURATED: u8 = 255;

pub const FUEL_COLS: usize = 67;
pub const FUEL_ROWS: usize = 33;
pub const FUEL_CELLS: usize = FUEL_COLS * FUEL_ROWS;
pub const FUEL_CELL_MM: u16 = 250;
pub const FUEL_CELL_M: f64 = FUEL_CELL_MM as f64 / 1000.0;
/// `balls_20th` counts in this many parts of a ball.
pub const FUEL_PER_BALL: f32 = 20.0;
const FUEL_HEADER: usize = 5;
const FUEL_BYTES: usize = FUEL_HEADER + 2 * FUEL_CELLS;

/// The struct topics: topic, NT type string, payload size (a multiple of it for an array), and the
/// schema the robot publishes at `/.schema/struct:<Name>`.
pub struct StructTopic {
    pub topic: &'static str,
    pub type_str: &'static str,
    pub name: &'static str,
    pub size: usize,
    pub schema: &'static str,
}

pub const STRUCTS: [StructTopic; 9] = [
    StructTopic {
        topic: STATE,
        type_str: "struct:DashState",
        name: "DashState",
        size: 2,
        schema: "enum {PARKED=1,HOLD=2,HUMAN=3,AUTO=4,FSD=5,TEST=6,FAULT=7,ESTOP=8} uint8 drive;\
                 enum {UNKNOWN=0,RED=1,BLUE=2} uint8 alliance",
    },
    StructTopic {
        topic: CLOCK,
        type_str: "struct:DashClock",
        name: "DashClock",
        size: 4,
        schema: "enum {NONE=0,AUTO=1,TELEOP=2} uint8 period;bool running;uint16 remaining_s",
    },
    StructTopic {
        topic: MOTION,
        type_str: "struct:DashMotion",
        name: "DashMotion",
        size: 25,
        schema: "float x;float y;float heading;float vx;float vy;float omega;bool localized",
    },
    StructTopic {
        topic: PATH,
        type_str: "struct:DashPathPoint[]",
        name: "DashPathPoint",
        size: 8,
        schema: "float x;float y",
    },
    StructTopic {
        topic: PATH_META,
        type_str: "struct:DashPathMeta",
        name: "DashPathMeta",
        size: 9,
        schema: "int16 contact_x_cm;int16 contact_y_cm;\
                 enum {NONE=0,STRUCTURE=1,ROBOT=2,PARTNER=3} uint8 contact_kind:4;\
                 enum {NONE=0,SLOWED=1,STEERED=2,FALLBACK_PLANNER=3,STOPPED=4} uint8 safety:4;\
                 uint8 contact_track;uint8 contact_t_20ms;uint8 disagree_cm;uint8 conf_pct",
    },
    StructTopic {
        topic: ROBOTS,
        type_str: "struct:DashRobot[]",
        name: "DashRobot",
        size: 12,
        schema: "uint8 id;enum {UNKNOWN=0,RED=1,BLUE=2} uint8 alliance;int16 x_cm;int16 y_cm;\
                 int8 vx_dmps;int8 vy_dmps;int8 heading_2deg;uint8 sigma_5cm;uint8 conf_pct;\
                 uint8 age_ds",
    },
    StructTopic {
        topic: FSD,
        type_str: "struct:DashFsd",
        name: "DashFsd",
        size: 9,
        schema: "enum {NONE=0,DRIVING=1,ARRIVED=2,UNREACHABLE=3} uint8 status:4;\
                 enum {NONE=0,ERRAND=1,GOTO_THEN_STOP=2} uint8 trip:4;int8 offense;int16 x_cm;\
                 int16 y_cm;int16 heading_mrad;enum {NONE=0,DRIVER_TAKEOVER=1,GAVE_UP=2,\
                 NO_ROUTE=3,INPUT_LOST=4,REACHED=5,DISABLED=6,SAFETY_GAVE_UP=7,CLEARED=8} uint8 ended",
    },
    StructTopic {
        topic: FSD_REFUSAL,
        type_str: "struct:DashFsdRefusal",
        name: "DashFsdRefusal",
        size: 3,
        schema: "uint8 seq;uint8 reason;uint8 source",
    },
    StructTopic {
        topic: FUEL,
        type_str: "struct:DashFuel",
        name: "DashFuel",
        size: FUEL_BYTES,
        schema: "uint8 source;uint8 cols;uint8 rows;uint16 cell_mm;uint8 balls_20th[2211];\
                 uint8 conf[2211]",
    },
];

pub fn struct_topic(topic: &str) -> Option<&'static StructTopic> {
    STRUCTS.iter().find(|s| s.topic == topic)
}

pub fn same_schema(a: &str, b: &str) -> bool {
    a.chars()
        .filter(|c| !c.is_whitespace())
        .eq(b.chars().filter(|c| !c.is_whitespace()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub core_major: i64,
    pub core_minor: i64,
    pub season: i64,
    pub game_rev: i64,
    pub boot_id: i64,
    pub caps: i64,
}

impl Hello {
    /// Fewer than six elements is a contract fault; elements after the sixth are a later minor's.
    pub fn decode(v: &[i64]) -> Option<Self> {
        let &[core_major, core_minor, season, game_rev, boot_id, caps, ..] = v else {
            return None;
        };
        Some(Self {
            core_major,
            core_minor,
            season,
            game_rev,
            boot_id,
            caps,
        })
    }

    pub fn has_fsd(&self) -> bool {
        self.caps & CAP_FSD != 0
    }

    pub fn caps(&self) -> Caps {
        let bit = |b: i64| self.caps & b != 0;
        Caps {
            fsd: bit(CAP_FSD),
            robots: bit(CAP_ROBOTS),
            fsd_cmd: bit(CAP_FSD_CMD) && bit(CAP_FSD),
            path_meta: bit(CAP_PATH_META),
            refusals: bit(CAP_REFUSALS) && bit(CAP_FSD),
            fsd_engage: bit(CAP_FSD_ENGAGE) && bit(CAP_FSD_CMD) && bit(CAP_FSD),
            fsd_cancel: bit(CAP_FSD_CANCEL) && bit(CAP_FSD_CMD) && bit(CAP_FSD),
            fuel: bit(CAP_FUEL),
            fsd_cmd_without_fsd: bit(CAP_FSD_CMD) && !bit(CAP_FSD),
            refusals_without_fsd: bit(CAP_REFUSALS) && !bit(CAP_FSD),
        }
    }
}

/// The `caps` bits of `/dash/hello` (section 10), as this dashboard reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    /// Bit 0: the robot may send `drive = FSD`, and a non-empty path under HUMAN is its proposal.
    pub fsd: bool,
    /// Bit 1: the robot publishes `/dash/robots`.
    pub robots: bool,
    /// Bit 2: the robot accepts `fsd.*` and publishes `/dash/fsd`. False when bit 0 is clear, as
    /// the spec says to ignore bit 2 then.
    pub fsd_cmd: bool,
    /// Bit 3: every `/dash/path` value comes with a `/dash/path/meta` value.
    pub path_meta: bool,
    /// Bit 4: the robot publishes `/dash/fsd/refusal`. False when bit 0 is clear.
    pub refusals: bool,
    /// Bit 5: the robot accepts `fsd.engage`. False when `fsd_cmd` is.
    pub fsd_engage: bool,
    /// Bit 6: the robot accepts `fsd.cancel`. False when `fsd_cmd` is.
    pub fsd_cancel: bool,
    /// Bit 7: the robot publishes `/dash/game/fuel`. Independent of FSD.
    pub fuel: bool,
    /// Bit 2 without bit 0: a contract fault.
    pub fsd_cmd_without_fsd: bool,
    /// Bit 4 without bit 0: a contract fault.
    pub refusals_without_fsd: bool,
}

/// What the robot is doing and who drives it (section 5), with the numbers on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DriveState {
    Parked = 1,
    Hold = 2,
    Human = 3,
    Auto = 4,
    Fsd = 5,
    Test = 6,
    Fault = 7,
    Estop = 8,
}

impl DriveState {
    pub const ALL: [DriveState; 8] = [
        DriveState::Parked,
        DriveState::Hold,
        DriveState::Human,
        DriveState::Auto,
        DriveState::Fsd,
        DriveState::Test,
        DriveState::Fault,
        DriveState::Estop,
    ];

    pub fn from_wire(b: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|s| *s as u8 == b)
    }

    pub fn name(self) -> &'static str {
        match self {
            DriveState::Parked => "PARKED",
            DriveState::Hold => "HOLD",
            DriveState::Human => "HUMAN",
            DriveState::Auto => "AUTO",
            DriveState::Fsd => "FSD",
            DriveState::Test => "TEST",
            DriveState::Fault => "FAULT",
            DriveState::Estop => "ESTOP",
        }
    }

    /// The "Robot enabled" column of the contract's drive table: the robot's own word, since the
    /// contract carries no separate enabled flag.
    pub fn is_enabled(self) -> bool {
        matches!(
            self,
            DriveState::Human | DriveState::Auto | DriveState::Fsd | DriveState::Test
        )
    }
}

/// `drive` as sent: 0 means the robot forgot to set it, 9 and up a newer minor's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    Known(DriveState),
    Unset,
    Unknown(u8),
}

impl Drive {
    pub fn from_wire(b: u8) -> Self {
        match (b, DriveState::from_wire(b)) {
            (_, Some(s)) => Drive::Known(s),
            (0, None) => Drive::Unset,
            (b, None) => Drive::Unknown(b),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DashState {
    pub drive: Drive,
    /// `None` for UNKNOWN or a value this dashboard does not know.
    pub is_red: Option<bool>,
}

impl DashState {
    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[drive, alliance] = b else { return None };
        Some(Self {
            drive: Drive::from_wire(drive),
            is_red: match alliance {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let drive = match self.drive {
            Drive::Known(s) => s as u8,
            Drive::Unset => 0,
            Drive::Unknown(b) => b,
        };
        let alliance = match self.is_red {
            Some(true) => 1,
            Some(false) => 2,
            None => 0,
        };
        vec![drive, alliance]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    None,
    Auto,
    Teleop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DashClock {
    pub period: Period,
    pub running: bool,
    pub remaining_s: u16,
}

impl DashClock {
    pub const NONE: Self = Self {
        period: Period::None,
        running: false,
        remaining_s: NO_CLOCK,
    };

    /// An unknown period reads as NONE, as the robot's own decoder does.
    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[period, running, lo, hi] = b else {
            return None;
        };
        Some(Self {
            period: match period {
                1 => Period::Auto,
                2 => Period::Teleop,
                _ => Period::None,
            },
            running: running != 0,
            remaining_s: u16::from_le_bytes([lo, hi]),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let period = match self.period {
            Period::None => 0,
            Period::Auto => 1,
            Period::Teleop => 2,
        };
        let [lo, hi] = self.remaining_s.to_le_bytes();
        vec![period, u8::from(self.running), lo, hi]
    }

    pub fn has_clock(&self) -> bool {
        self.remaining_s != NO_CLOCK
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DashMotion {
    pub x: f32,
    pub y: f32,
    pub heading: f32,
    pub vx: f32,
    pub vy: f32,
    pub omega: f32,
    pub localized: bool,
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl DashMotion {
    /// Non-finite fields break a rule the robot must keep, so such a sample is refused.
    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() != 25 {
            return None;
        }
        let m = Self {
            x: f32_at(b, 0),
            y: f32_at(b, 4),
            heading: f32_at(b, 8),
            vx: f32_at(b, 12),
            vy: f32_at(b, 16),
            omega: f32_at(b, 20),
            localized: b[24] != 0,
        };
        [m.x, m.y, m.heading, m.vx, m.vy, m.omega]
            .iter()
            .all(|v| v.is_finite())
            .then_some(m)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(25);
        for v in [self.x, self.y, self.heading, self.vx, self.vy, self.omega] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.push(u8::from(self.localized));
        out
    }
}

pub fn decode_path(b: &[u8]) -> Option<Vec<[f32; 2]>> {
    if b.len() % 8 != 0 {
        return None;
    }
    let points: Vec<[f32; 2]> = b
        .chunks_exact(8)
        .map(|p| [f32_at(p, 0), f32_at(p, 4)])
        .collect();
    points
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(points)
}

pub fn encode_path(points: &[[f32; 2]]) -> Vec<u8> {
    points
        .iter()
        .flat_map(|[x, y]| x.to_le_bytes().into_iter().chain(y.to_le_bytes()))
        .collect()
}

fn i16_at(b: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([b[i], b[i + 1]])
}

/// A bumper colour as sent in `DashState.alliance` and `DashRobot.alliance`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Alliance {
    #[default]
    Unknown,
    Red,
    Blue,
    /// 3 or above: drawn neutral, like `Unknown`.
    Other(u8),
}

impl Alliance {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => Alliance::Unknown,
            1 => Alliance::Red,
            2 => Alliance::Blue,
            b => Alliance::Other(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Alliance::Unknown => 0,
            Alliance::Red => 1,
            Alliance::Blue => 2,
            Alliance::Other(b) => b,
        }
    }
}

/// What a path is predicted to touch despite the safety layer (section 9.3). Only `Robot` and
/// `Partner` name a robot to highlight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContactKind {
    #[default]
    None,
    Structure,
    /// A likely-foul contact with a robot not known to be a partner.
    Robot,
    /// A hard contact with an alliance partner.
    Partner,
    /// 4 to 15: a contact of unknown kind, no robot highlighted.
    Unknown(u8),
}

impl ContactKind {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => ContactKind::None,
            1 => ContactKind::Structure,
            2 => ContactKind::Robot,
            3 => ContactKind::Partner,
            b => ContactKind::Unknown(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            ContactKind::None => 0,
            ContactKind::Structure => 1,
            ContactKind::Robot => 2,
            ContactKind::Partner => 3,
            ContactKind::Unknown(b) => b,
        }
    }

    pub fn names_a_robot(self) -> bool {
        matches!(self, ContactKind::Robot | ContactKind::Partner)
    }
}

/// The strongest safety layer action since the previous meta value (section 9.3). Strength is
/// the wire number, so [`Safety::Unknown`] ranks above `Stopped`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Safety {
    #[default]
    None,
    Slowed,
    Steered,
    FallbackPlanner,
    Stopped,
    /// 5 to 15: "safety layer stepped in" with no kind.
    Unknown(u8),
}

impl Safety {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => Safety::None,
            1 => Safety::Slowed,
            2 => Safety::Steered,
            3 => Safety::FallbackPlanner,
            4 => Safety::Stopped,
            b => Safety::Unknown(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Safety::None => 0,
            Safety::Slowed => 1,
            Safety::Steered => 2,
            Safety::FallbackPlanner => 3,
            Safety::Stopped => 4,
            Safety::Unknown(b) => b,
        }
    }

    pub fn stronger(self, other: Self) -> Self {
        if other.to_wire() > self.to_wire() {
            other
        } else {
            self
        }
    }
}

/// `/dash/path/meta` in wire units (section 9.3). Use the accessors for metres and seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DashPathMeta {
    pub contact_x_cm: i16,
    pub contact_y_cm: i16,
    pub contact_kind: ContactKind,
    pub safety: Safety,
    /// 0: structure, no contact, or a robot that is not listed.
    pub contact_track: u8,
    pub contact_t_20ms: u8,
    /// 255: unknown. 254: 2.54 m or more.
    pub disagree_cm: u8,
    /// Reserved in 1.1: always 255 and never read.
    pub conf_pct: u8,
}

impl DashPathMeta {
    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[
            _,
            _,
            _,
            _,
            kinds,
            contact_track,
            contact_t_20ms,
            disagree_cm,
            conf_pct,
        ] = b
        else {
            return None;
        };
        Some(Self {
            contact_x_cm: i16_at(b, 0),
            contact_y_cm: i16_at(b, 2),
            contact_kind: ContactKind::from_wire(kinds & 0x0F),
            safety: Safety::from_wire(kinds >> 4),
            contact_track,
            contact_t_20ms,
            disagree_cm,
            conf_pct,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9);
        out.extend_from_slice(&self.contact_x_cm.to_le_bytes());
        out.extend_from_slice(&self.contact_y_cm.to_le_bytes());
        out.push((self.contact_kind.to_wire() & 0x0F) | (self.safety.to_wire() << 4));
        out.extend([
            self.contact_track,
            self.contact_t_20ms,
            self.disagree_cm,
            self.conf_pct,
        ]);
        out
    }

    pub fn has_contact(&self) -> bool {
        self.contact_kind != ContactKind::None
    }

    /// Blue-origin metres of the first predicted contact.
    pub fn contact_point_m(&self) -> Option<[f64; 2]> {
        self.has_contact().then(|| {
            [
                f64::from(self.contact_x_cm) / 100.0,
                f64::from(self.contact_y_cm) / 100.0,
            ]
        })
    }

    /// Seconds after the value's timestamp.
    pub fn contact_after_s(&self) -> Option<f64> {
        self.has_contact()
            .then(|| f64::from(self.contact_t_20ms) * 0.02)
    }

    /// The `/dash/robots` id to highlight: only for a robot or partner contact.
    pub fn contact_robot_id(&self) -> Option<u8> {
        (self.contact_kind.names_a_robot() && self.contact_track != 0).then_some(self.contact_track)
    }

    pub fn disagreement_m(&self) -> Option<f64> {
        (self.disagree_cm != SATURATED).then(|| f64::from(self.disagree_cm) / 100.0)
    }
}

/// One element of `/dash/robots` in wire units (section 9.4). The accessors apply the
/// sentinels and the dashboard's unknown-value rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DashRobot {
    /// A track id: a new id is a new robot. PWRDrive ids are temporary.
    pub id: u8,
    pub alliance: Alliance,
    pub x_cm: i16,
    pub y_cm: i16,
    pub vx_dmps: i8,
    pub vy_dmps: i8,
    pub heading_2deg: i8,
    pub sigma_5cm: u8,
    pub conf_pct: u8,
    pub age_ds: u8,
}

impl DashRobot {
    pub const SIZE: usize = 12;

    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[
            id,
            alliance,
            _,
            _,
            _,
            _,
            vx,
            vy,
            heading,
            sigma_5cm,
            conf_pct,
            age_ds,
        ] = b
        else {
            return None;
        };
        Some(Self {
            id,
            alliance: Alliance::from_wire(alliance),
            x_cm: i16_at(b, 2),
            y_cm: i16_at(b, 4),
            vx_dmps: vx as i8,
            vy_dmps: vy as i8,
            heading_2deg: heading as i8,
            sigma_5cm,
            conf_pct,
            age_ds,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::SIZE);
        out.extend([self.id, self.alliance.to_wire()]);
        out.extend_from_slice(&self.x_cm.to_le_bytes());
        out.extend_from_slice(&self.y_cm.to_le_bytes());
        out.extend([
            self.vx_dmps as u8,
            self.vy_dmps as u8,
            self.heading_2deg as u8,
        ]);
        out.extend([self.sigma_5cm, self.conf_pct, self.age_ds]);
        out
    }

    /// Blue-origin metres.
    pub fn position_m(&self) -> [f64; 2] {
        [f64::from(self.x_cm) / 100.0, f64::from(self.y_cm) / 100.0]
    }

    /// Field m/s. -128 on either component is unknown.
    pub fn velocity_mps(&self) -> Option<[f64; 2]> {
        (self.vx_dmps != NO_VELOCITY && self.vy_dmps != NO_VELOCITY).then(|| {
            [
                f64::from(self.vx_dmps) / 10.0,
                f64::from(self.vy_dmps) / 10.0,
            ]
        })
    }

    /// Radians, WPILib frame. -128 and anything outside -90 to 89 are unknown. Never infer it
    /// from velocity: PWRDrive always sends -128.
    pub fn heading_rad(&self) -> Option<f64> {
        (self.heading_2deg != NO_ROBOT_HEADING && (-90..=89).contains(&self.heading_2deg))
            .then(|| f64::from(self.heading_2deg) * 2.0_f64.to_radians())
    }

    /// 1-sigma position error, the major axis for PWRDrive. 12.75 m when saturated.
    pub fn sigma_m(&self) -> f64 {
        f64::from(self.sigma_5cm) * 0.05
    }

    pub fn sigma_saturated(&self) -> bool {
        self.sigma_5cm == SATURATED
    }

    /// 0 to 1, or `None` above 100 % (draw outline only).
    pub fn confidence(&self) -> Option<f64> {
        (self.conf_pct <= 100).then(|| f64::from(self.conf_pct) / 100.0)
    }

    /// Since a camera last saw it, counted back from the value's timestamp. 25.5 s when
    /// saturated.
    pub fn age_s(&self) -> f64 {
        f64::from(self.age_ds) / 10.0
    }

    pub fn age_saturated(&self) -> bool {
        self.age_ds == SATURATED
    }
}

/// 0 to 8 robots. A partial element or more than 8 is a contract fault.
pub fn decode_robots(b: &[u8]) -> Option<Vec<DashRobot>> {
    let (robots, rest) = b.as_chunks::<{ DashRobot::SIZE }>();
    if !rest.is_empty() || robots.len() > MAX_ROBOTS {
        return None;
    }
    robots.iter().map(|r| DashRobot::decode(r)).collect()
}

pub fn encode_robots(robots: &[DashRobot]) -> Vec<u8> {
    robots.iter().flat_map(DashRobot::encode).collect()
}

/// `DashFsd.status` (section 9.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FsdStatus {
    /// FSD is off and no arrival is showing.
    #[default]
    None,
    /// `drive` is FSD: driving to the trip's target, or FSD's own play with no trip.
    Driving,
    /// A trip just reached its target, shown for `ARRIVED_S`.
    Arrived,
    /// `drive` is FSD, a trip is active, no route right now: the robot holds.
    Unreachable,
    /// 4 to 15: drawn neutral with a debug notice.
    Unknown(u8),
}

impl FsdStatus {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => FsdStatus::None,
            1 => FsdStatus::Driving,
            2 => FsdStatus::Arrived,
            3 => FsdStatus::Unreachable,
            b => FsdStatus::Unknown(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            FsdStatus::None => 0,
            FsdStatus::Driving => 1,
            FsdStatus::Arrived => 2,
            FsdStatus::Unreachable => 3,
            FsdStatus::Unknown(b) => b,
        }
    }
}

/// `DashFsd.trip` (section 9.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Trip {
    #[default]
    None,
    /// Engaged: go to the target, then carry on with FSD's own play.
    Errand,
    /// Engaged by a tap from HUMAN: go to the target, stop, hand back.
    GotoThenStop,
    /// 3 to 15: the pin without a trip look, with a debug notice.
    Unknown(u8),
}

impl Trip {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => Trip::None,
            1 => Trip::Errand,
            2 => Trip::GotoThenStop,
            b => Trip::Unknown(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Trip::None => 0,
            Trip::Errand => 1,
            Trip::GotoThenStop => 2,
            Trip::Unknown(b) => b,
        }
    }
}

/// `DashFsd.ended`: why FSD last ended (section 9.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EndReason {
    /// FSD has not ended since the last engage, or never engaged this boot.
    #[default]
    None,
    DriverTakeover,
    GaveUp,
    NoRoute,
    InputLost,
    Reached,
    Disabled,
    SafetyGaveUp,
    Cleared,
    /// 9 to 255: an end the driver did not start, labelled "unknown reason N".
    Unknown(u8),
}

/// How the HUD marks an end (section 9.5, "HUD use").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndCue {
    /// `DISABLED`: the drive state view covers it.
    Nothing,
    FallingChime,
    /// The driver did not start this.
    FallingChimeUrgent,
}

impl EndReason {
    /// The robot's precedence when several ends apply in one loop, first wins.
    pub const PRECEDENCE: [EndReason; 8] = [
        EndReason::Disabled,
        EndReason::DriverTakeover,
        EndReason::InputLost,
        EndReason::SafetyGaveUp,
        EndReason::Cleared,
        EndReason::NoRoute,
        EndReason::GaveUp,
        EndReason::Reached,
    ];

    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => EndReason::None,
            1 => EndReason::DriverTakeover,
            2 => EndReason::GaveUp,
            3 => EndReason::NoRoute,
            4 => EndReason::InputLost,
            5 => EndReason::Reached,
            6 => EndReason::Disabled,
            7 => EndReason::SafetyGaveUp,
            8 => EndReason::Cleared,
            b => EndReason::Unknown(b),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            EndReason::None => 0,
            EndReason::DriverTakeover => 1,
            EndReason::GaveUp => 2,
            EndReason::NoRoute => 3,
            EndReason::InputLost => 4,
            EndReason::Reached => 5,
            EndReason::Disabled => 6,
            EndReason::SafetyGaveUp => 7,
            EndReason::Cleared => 8,
            EndReason::Unknown(b) => b,
        }
    }

    pub fn cue(self) -> EndCue {
        match self {
            EndReason::Disabled => EndCue::Nothing,
            EndReason::None
            | EndReason::DriverTakeover
            | EndReason::Reached
            | EndReason::Cleared => EndCue::FallingChime,
            EndReason::GaveUp
            | EndReason::NoRoute
            | EndReason::InputLost
            | EndReason::SafetyGaveUp
            | EndReason::Unknown(_) => EndCue::FallingChimeUrgent,
        }
    }
}

/// A trip's target as the robot echoes it, after any adjustment by the robot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FsdTarget {
    /// Blue-origin metres.
    pub x_m: f64,
    pub y_m: f64,
    /// Radians, `None` when the robot picks. Shown clamped to plus or minus 3.142.
    pub heading_rad: Option<f64>,
}

/// `/dash/fsd` in wire units (section 9.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DashFsd {
    pub status: FsdStatus,
    pub trip: Trip,
    /// The stance, -100 (only defense) to 100 (only offense).
    pub offense: i8,
    pub x_cm: i16,
    pub y_cm: i16,
    /// [`NO_HEADING_MRAD`]: none given.
    pub heading_mrad: i16,
    pub ended: EndReason,
}

impl DashFsd {
    /// What the robot publishes after a boot.
    pub const START: Self = Self {
        status: FsdStatus::None,
        trip: Trip::None,
        offense: 0,
        x_cm: 0,
        y_cm: 0,
        heading_mrad: NO_HEADING_MRAD,
        ended: EndReason::None,
    };

    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[kinds, offense, _, _, _, _, _, _, ended] = b else {
            return None;
        };
        Some(Self {
            status: FsdStatus::from_wire(kinds & 0x0F),
            trip: Trip::from_wire(kinds >> 4),
            offense: offense as i8,
            x_cm: i16_at(b, 2),
            y_cm: i16_at(b, 4),
            heading_mrad: i16_at(b, 6),
            ended: EndReason::from_wire(ended),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9);
        out.push((self.status.to_wire() & 0x0F) | (self.trip.to_wire() << 4));
        out.push(self.offense as u8);
        for v in [self.x_cm, self.y_cm, self.heading_mrad] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.push(self.ended.to_wire());
        out
    }

    /// The pin: the active trip's target, or during `ARRIVED` the one reached.
    pub fn target(&self) -> Option<FsdTarget> {
        (self.trip != Trip::None).then(|| FsdTarget {
            x_m: f64::from(self.x_cm) / 100.0,
            y_m: f64::from(self.y_cm) / 100.0,
            heading_rad: (self.heading_mrad != NO_HEADING_MRAD).then(|| {
                f64::from(self.heading_mrad.clamp(-HEADING_MRAD_MAX, HEADING_MRAD_MAX)) / 1000.0
            }),
        })
    }

    /// The stance shown clamped to -100 to 100.
    pub fn stance(&self) -> i8 {
        self.offense.clamp(-OFFENSE_MAX, OFFENSE_MAX)
    }

    /// A value is out of range when it needs clamping to show (a debug notice).
    pub fn out_of_range(&self) -> bool {
        self.offense != self.stance()
            || (self.heading_mrad != NO_HEADING_MRAD
                && !(-HEADING_MRAD_MAX..=HEADING_MRAD_MAX).contains(&self.heading_mrad))
    }

    /// The valid combinations of `status`, `trip` and `drive` (section 9.5). `None` when
    /// `status` or `trip` is a later minor's value, which has its own notice.
    pub fn conforms_with(&self, drive: DriveState) -> Option<bool> {
        use FsdStatus as S;
        use Trip as T;
        let fsd = drive == DriveState::Fsd;
        Some(match (self.status, self.trip) {
            (S::Unknown(_), _) | (_, T::Unknown(_)) => return None,
            (S::None, T::None) => !fsd,
            (S::Driving, T::None) => fsd,
            (S::Driving | S::Unreachable, T::Errand | T::GotoThenStop) => fsd,
            (S::Arrived, T::Errand) => fsd && self.ended == EndReason::None,
            (S::Arrived, T::GotoThenStop) => {
                drive == DriveState::Human && self.ended == EndReason::Reached
            }
            _ => false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckResult {
    Applied,
    NotAllowed,
    BadArguments,
    UnknownCommand,
    WrongBootId,
    Malformed,
    /// The robot's engage check refused a `fsd.goto` or `fsd.engage` from HUMAN: unsafe or
    /// unroutable right now, so a retry a moment later may pass.
    EngageRefused,
    Other(i64),
}

impl AckResult {
    pub fn from_wire(v: i64) -> Self {
        match v {
            0 => AckResult::Applied,
            1 => AckResult::NotAllowed,
            2 => AckResult::BadArguments,
            3 => AckResult::UnknownCommand,
            4 => AckResult::WrongBootId,
            5 => AckResult::Malformed,
            6 => AckResult::EngageRefused,
            v => AckResult::Other(v),
        }
    }

    pub fn to_wire(self) -> i64 {
        match self {
            AckResult::Applied => 0,
            AckResult::NotAllowed => 1,
            AckResult::BadArguments => 2,
            AckResult::UnknownCommand => 3,
            AckResult::WrongBootId => 4,
            AckResult::Malformed => 5,
            AckResult::EngageRefused => 6,
            AckResult::Other(v) => v,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ack {
    pub nonce: i64,
    pub result: AckResult,
}

impl Ack {
    pub fn decode(v: &[i64]) -> Option<Self> {
        let &[nonce, result] = v else { return None };
        Some(Self {
            nonce,
            result: AckResult::from_wire(result),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalSource {
    Driver,
    /// An `fsd.goto` or `fsd.engage` on `/dash/cmd`, which its ack already reports.
    Command,
    /// Shown as for [`Self::Driver`], with a notice.
    Unknown(u8),
}

impl RefusalSource {
    pub fn from_wire(b: u8) -> Self {
        match b {
            0 => RefusalSource::Driver,
            1 => RefusalSource::Command,
            n => RefusalSource::Unknown(n),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            RefusalSource::Driver => 0,
            RefusalSource::Command => 1,
            RefusalSource::Unknown(n) => n,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DashFsdRefusal {
    pub seq: u8,
    pub reason: AckResult,
    pub source: RefusalSource,
}

impl DashFsdRefusal {
    pub fn decode(b: &[u8]) -> Option<Self> {
        let &[seq, reason, source] = b else {
            return None;
        };
        Some(Self {
            seq,
            reason: AckResult::from_wire(reason.into()),
            source: RefusalSource::from_wire(source),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        vec![self.seq, self.reason.to_wire() as u8, self.source.to_wire()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuelSource {
    SimulatedCameras,
    RealCameras,
    /// The map is hidden.
    Unknown(u8),
}

impl FuelSource {
    pub fn from_wire(b: u8) -> Self {
        match b {
            1 => FuelSource::SimulatedCameras,
            2 => FuelSource::RealCameras,
            n => FuelSource::Unknown(n),
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            FuelSource::SimulatedCameras => 1,
            FuelSource::RealCameras => 2,
            FuelSource::Unknown(n) => n,
        }
    }
}

/// Where the robot's cameras saw balls. Cell `row * FUEL_COLS + col` covers `FUEL_CELL_M` squares
/// from the blue corner, x with `col` and y with `row`, and is never flipped by alliance. The grid
/// is slightly larger than the carpet, so drawing clips it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashFuel {
    pub source: FuelSource,
    /// Twentieths of a ball, 255 for 12.75 or more. The robot has already faded it by age, so
    /// `conf` must not dim it again.
    pub balls_20th: [u8; FUEL_CELLS],
    /// `255 * exp(-age / 3 s)` since a camera last saw the cell. At 0 the cell is unknown, not
    /// empty.
    pub conf: [u8; FUEL_CELLS],
}

impl DashFuel {
    pub fn unseen(source: FuelSource) -> Self {
        Self {
            source,
            balls_20th: [0; FUEL_CELLS],
            conf: [0; FUEL_CELLS],
        }
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() != FUEL_BYTES {
            return None;
        }
        let (header, cells) = b.split_at(FUEL_HEADER);
        let (balls, conf) = cells.split_at(FUEL_CELLS);
        let cell_mm = u16::from_le_bytes([header[3], header[4]]);
        if (usize::from(header[1]), usize::from(header[2]), cell_mm)
            != (FUEL_COLS, FUEL_ROWS, FUEL_CELL_MM)
        {
            return None;
        }
        Some(Self {
            source: FuelSource::from_wire(header[0]),
            balls_20th: balls.try_into().ok()?,
            conf: conf.try_into().ok()?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FUEL_BYTES);
        out.extend([self.source.to_wire(), FUEL_COLS as u8, FUEL_ROWS as u8]);
        out.extend(FUEL_CELL_MM.to_le_bytes());
        out.extend(self.balls_20th);
        out.extend(self.conf);
        out
    }

    /// Faded by age. 0 for an empty cell and for an unknown one: both are drawn transparent.
    pub fn balls(&self, col: usize, row: usize) -> f32 {
        f32::from(self.balls_20th[row * FUEL_COLS + col]) / FUEL_PER_BALL
    }
}

/// `[boot_id, nonce, name, arg...]`, numbers in decimal.
pub fn encode_cmd(boot_id: i64, nonce: i64, name: &str, args: &[String]) -> Vec<String> {
    let mut out = vec![boot_id.to_string(), nonce.to_string(), name.to_owned()];
    out.extend(args.iter().cloned());
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub boot_id: i64,
    pub nonce: i64,
    pub name: String,
    pub args: Vec<String>,
}

impl Cmd {
    pub fn decode(v: &[String]) -> Option<Self> {
        let [boot_id, nonce, name, args @ ..] = v else {
            return None;
        };
        Some(Self {
            boot_id: boot_id.parse().ok()?,
            nonce: nonce.parse().ok()?,
            name: name.clone(),
            args: args.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    /// Every cell not in `cells` (col, row, balls_20th, conf) is 0.
    fn assert_fuel_golden(bytes: &[u8], source: FuelSource, cells: &[(usize, usize, u8, u8)]) {
        let mut want = DashFuel::unseen(source);
        for &(col, row, balls, conf) in cells {
            want.balls_20th[row * 67 + col] = balls;
            want.conf[row * 67 + col] = conf;
        }
        assert!(DashFuel::decode(bytes).as_ref() == Some(&want));
        assert!(want.encode() == bytes);
    }

    fn fuel_bytes() -> Vec<u8> {
        let mut b = vec![0; 4427];
        b[..5].copy_from_slice(&hex("01 43 21 FA 00"));
        b
    }

    #[test]
    fn fuel_bytes_are_where_the_spec_puts_them() {
        let mut b = fuel_bytes();
        for (at, v) in [(5, 7), (6, 20), (72, 40), (2215, 255)] {
            b[at] = v;
        }
        for (at, v) in [(2216, 255), (2217, 128), (2283, 94), (4425, 9), (4426, 1)] {
            b[at] = v;
        }
        let cells = [
            (0, 0, 7, 255),
            (1, 0, 20, 128),
            (0, 1, 40, 94),
            (65, 32, 0, 9),
            (66, 32, 255, 1),
        ];
        assert_fuel_golden(&b, FuelSource::SimulatedCameras, &cells);
        let fuel = DashFuel::decode(&b).unwrap();
        assert_eq!((fuel.balls(1, 0), fuel.balls(0, 1)), (1.0, 2.0));
        assert_eq!((fuel.balls(66, 32), fuel.balls(3, 3)), (12.75, 0.0));
        b[0] = 2;
        assert_fuel_golden(&b, FuelSource::RealCameras, &cells);
        for n in [0, 3, 255] {
            b[0] = n;
            assert_fuel_golden(&b, FuelSource::Unknown(n), &cells);
        }
    }

    #[test]
    fn golden_fuel_bytes_of_the_sender() {
        let mut b = fuel_bytes();
        for (at, v) in [
            (390, 0x03),
            (695, 0x14),
            (1355, 0xff),
            (2215, 0x2e),
            (2422, 0xff),
            (2601, 0x5e),
            (2906, 0x80),
            (3566, 0xff),
            (4426, 0x33),
        ] {
            b[at] = v;
        }
        let cells = [
            (5, 3, 0, 255),
            (50, 5, 3, 94),
            (20, 10, 20, 128),
            (10, 20, 255, 255),
            (66, 32, 46, 51),
        ];
        assert_fuel_golden(&b, FuelSource::SimulatedCameras, &cells);
    }

    #[test]
    fn fuel_of_another_size_is_refused() {
        let good = fuel_bytes();
        assert!(DashFuel::decode(&good).is_some());
        let longer = [&good[..], &[0]].concat();
        for b in [&[][..], &good[..5], &good[..4426], &longer] {
            assert!(DashFuel::decode(b).is_none(), "{} bytes", b.len());
        }
        for (at, v) in [(1, 66), (2, 34), (3, 251), (4, 1)] {
            let mut b = good.clone();
            b[at] = v;
            assert!(DashFuel::decode(&b).is_none(), "byte {at}");
        }
        let mut swapped = good.clone();
        swapped.swap(1, 2);
        assert!(DashFuel::decode(&swapped).is_none());
    }

    #[test]
    fn the_fuel_capability_stands_alone() {
        let caps = |caps| Hello::decode(&[1, 3, 2027, 0, 7, caps]).unwrap().caps();
        assert_eq!(
            caps(128),
            Caps {
                fuel: true,
                ..Default::default()
            }
        );
        assert!(!caps(127).fuel);
    }

    #[test]
    fn golden_bytes_of_the_spec() {
        assert_eq!(
            DashState::decode(&hex("03 01")),
            Some(DashState {
                drive: Drive::Known(DriveState::Human),
                is_red: Some(true)
            })
        );
        assert_eq!(
            DashClock::decode(&hex("02 01 87 00")),
            Some(DashClock {
                period: Period::Teleop,
                running: true,
                remaining_s: 135
            })
        );
        let mut motion = hex("00 00 80 3F 00 00 00 40 00 00 00 3F");
        motion.extend([0; 12]);
        motion.push(1);
        assert_eq!(
            DashMotion::decode(&motion),
            Some(DashMotion {
                x: 1.0,
                y: 2.0,
                heading: 0.5,
                localized: true,
                ..Default::default()
            })
        );
        assert_eq!(
            decode_path(&hex("00 00 80 3F 00 00 00 40")),
            Some(vec![[1.0, 2.0]])
        );
    }

    /// The bytes `ByteBuffer` (little-endian, as WPILib's struct serializer sets it) writes in the
    /// robot's `DashState`, `DashClock`, `DashMotion` and `DashPathPoint` `pack`.
    #[test]
    fn bytes_as_the_robot_packs_them() {
        for (drive, b) in [
            (DriveState::Parked, 1),
            (DriveState::Hold, 2),
            (DriveState::Human, 3),
            (DriveState::Auto, 4),
            (DriveState::Fsd, 5),
            (DriveState::Test, 6),
            (DriveState::Fault, 7),
            (DriveState::Estop, 8),
        ] {
            for (alliance, is_red) in [(0u8, None), (1, Some(true)), (2, Some(false))] {
                let decoded = DashState::decode(&[b, alliance]).unwrap();
                assert_eq!(decoded.drive, Drive::Known(drive));
                assert_eq!(decoded.is_red, is_red);
                assert_eq!(decoded.encode(), vec![b, alliance]);
            }
        }
        assert_eq!(DashState::decode(&[0, 1]).unwrap().drive, Drive::Unset);
        assert_eq!(
            DashState::decode(&[99, 1]).unwrap().drive,
            Drive::Unknown(99)
        );
        assert_eq!(DashState::decode(&[3, 7]).unwrap().is_red, None);
        assert_eq!(DashState::decode(&[3]), None);
        assert_eq!(DashState::decode(&[3, 1, 0]), None);

        assert_eq!(
            DashClock::decode(&[0, 0, 0xFF, 0xFF]),
            Some(DashClock::NONE)
        );
        assert!(!DashClock::NONE.has_clock());
        let auto = DashClock {
            period: Period::Auto,
            running: true,
            remaining_s: 15,
        };
        assert_eq!(auto.encode(), vec![1, 1, 15, 0]);
        assert_eq!(DashClock::decode(&auto.encode()), Some(auto));
        assert_eq!(
            DashClock::decode(&[2, 0, 0x2C, 0x01]).unwrap().remaining_s,
            300
        );
        assert_eq!(DashClock::decode(&[1, 1, 0]), None);

        let m = DashMotion {
            x: 8.27,
            y: -4.1,
            heading: 3.5,
            vx: 1.25,
            vy: -0.5,
            omega: 0.75,
            localized: false,
        };
        let bytes = m.encode();
        assert_eq!(bytes.len(), 25);
        assert_eq!(&bytes[0..4], &8.27f32.to_le_bytes());
        assert_eq!(&bytes[20..24], &0.75f32.to_le_bytes());
        assert_eq!(bytes[24], 0);
        assert_eq!(DashMotion::decode(&bytes), Some(m));
        assert_eq!(DashMotion::decode(&bytes[..24]), None);
        let mut nan = bytes.clone();
        nan[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(DashMotion::decode(&nan), None);

        let path: Vec<[f32; 2]> = (0..16)
            .map(|k| [k as f32 * 0.25, 4.0 - k as f32 * 0.1])
            .collect();
        let bytes = encode_path(&path);
        assert_eq!(bytes.len(), 128);
        assert_eq!(decode_path(&bytes), Some(path));
        assert_eq!(
            decode_path(&[]),
            Some(Vec::new()),
            "planner running, no plan"
        );
        assert_eq!(decode_path(&bytes[..12]), None);
    }

    #[test]
    fn schemas_match_the_robot_ignoring_whitespace() {
        let robot = [
            "enum {PARKED=1,HOLD=2,HUMAN=3,AUTO=4,FSD=5,TEST=6,FAULT=7,ESTOP=8} uint8 drive;enum {UNKNOWN=0,RED=1,BLUE=2} uint8 alliance",
            "enum {NONE=0,AUTO=1,TELEOP=2} uint8 period;bool running;uint16 remaining_s",
            "float x;float y;float heading;float vx;float vy;float omega;bool localized",
            "float x;float y",
        ];
        for (s, robot) in STRUCTS.iter().zip(robot) {
            assert!(same_schema(s.schema, robot), "{}", s.name);
        }
        let exact = [
            "enum {PARKED=1,HOLD=2,HUMAN=3,AUTO=4,FSD=5,TEST=6,FAULT=7,ESTOP=8} uint8 drive;enum {UNKNOWN=0,RED=1,BLUE=2} uint8 alliance",
            "enum {NONE=0,AUTO=1,TELEOP=2} uint8 period;bool running;uint16 remaining_s",
            "float x;float y;float heading;float vx;float vy;float omega;bool localized",
            "float x;float y",
            "int16 contact_x_cm;int16 contact_y_cm;enum {NONE=0,STRUCTURE=1,ROBOT=2,PARTNER=3} uint8 contact_kind:4;enum {NONE=0,SLOWED=1,STEERED=2,FALLBACK_PLANNER=3,STOPPED=4} uint8 safety:4;uint8 contact_track;uint8 contact_t_20ms;uint8 disagree_cm;uint8 conf_pct",
            "uint8 id;enum {UNKNOWN=0,RED=1,BLUE=2} uint8 alliance;int16 x_cm;int16 y_cm;int8 vx_dmps;int8 vy_dmps;int8 heading_2deg;uint8 sigma_5cm;uint8 conf_pct;uint8 age_ds",
            "enum {NONE=0,DRIVING=1,ARRIVED=2,UNREACHABLE=3} uint8 status:4;enum {NONE=0,ERRAND=1,GOTO_THEN_STOP=2} uint8 trip:4;int8 offense;int16 x_cm;int16 y_cm;int16 heading_mrad;enum {NONE=0,DRIVER_TAKEOVER=1,GAVE_UP=2,NO_ROUTE=3,INPUT_LOST=4,REACHED=5,DISABLED=6,SAFETY_GAVE_UP=7,CLEARED=8} uint8 ended",
            "uint8 seq;uint8 reason;uint8 source",
            "uint8 source;uint8 cols;uint8 rows;uint16 cell_mm;uint8 balls_20th[2211];uint8 conf[2211]",
        ];
        for (s, exact) in STRUCTS.iter().zip(exact) {
            assert_eq!(
                s.schema, exact,
                "{} is the spec's string byte for byte",
                s.name
            );
        }
        assert_eq!(STRUCTS.len(), exact.len());
        assert_eq!(
            struct_topic(FSD_REFUSAL).map(|s| (s.type_str, s.size)),
            Some(("struct:DashFsdRefusal", 3))
        );
        assert_eq!(struct_topic(ROBOTS).unwrap().type_str, "struct:DashRobot[]");
        assert_eq!(struct_topic(FSD).unwrap().size, 9);
        assert!(!same_schema("float x;float y", "float x;double y"));
        assert_eq!(
            struct_topic(PATH).unwrap().type_str,
            "struct:DashPathPoint[]"
        );
    }

    #[test]
    fn refusal_golden_bytes() {
        let stick = DashFsdRefusal {
            seq: 3,
            reason: AckResult::EngageRefused,
            source: RefusalSource::Driver,
        };
        let wrapped = DashFsdRefusal {
            seq: 0,
            reason: AckResult::NotAllowed,
            source: RefusalSource::Command,
        };
        for (value, bytes) in [(stick, "03 06 00"), (wrapped, "00 01 01")] {
            assert_eq!(DashFsdRefusal::decode(&hex(bytes)), Some(value));
            assert_eq!(value.encode(), hex(bytes));
        }
        let odd = DashFsdRefusal::decode(&hex("09 2A 07")).unwrap();
        assert_eq!(
            (odd.reason, odd.source),
            (AckResult::Other(42), RefusalSource::Unknown(7))
        );
        assert_eq!(DashFsdRefusal::decode(&hex("03 06")), None);
        assert_eq!(DashFsdRefusal::decode(&hex("03 06 00 00")), None);
    }

    #[test]
    fn hello_of_every_minor_decodes() {
        for minor in [0, 1, 2] {
            let h = Hello::decode(&[1, minor, 2027, 0, 123456789, 31]).unwrap();
            assert_eq!((h.core_major, h.core_minor), (1, minor));
        }
    }

    #[test]
    fn hello_caps_bits() {
        let caps = |c| {
            Hello::decode(&[1, 1, 2027, 0, 123456789, c])
                .unwrap()
                .caps()
        };
        assert_eq!(caps(0), Caps::default());
        assert_eq!(
            caps(1),
            Caps {
                fsd: true,
                ..Default::default()
            }
        );
        assert_eq!(
            caps(15),
            Caps {
                fsd: true,
                robots: true,
                fsd_cmd: true,
                path_meta: true,
                ..Default::default()
            }
        );
        assert_eq!(
            caps(31),
            Caps {
                fsd: true,
                robots: true,
                fsd_cmd: true,
                path_meta: true,
                refusals: true,
                ..Default::default()
            }
        );
        let refusals_alone = caps(16);
        assert!(
            !refusals_alone.refusals && refusals_alone.refusals_without_fsd,
            "bit 4 is ignored without bit 0"
        );
        assert!(
            caps(17).refusals && !caps(17).fsd_cmd,
            "independent of bit 2"
        );
        let lone = caps(4);
        assert!(
            !lone.fsd_cmd && lone.fsd_cmd_without_fsd,
            "bit 2 is ignored without bit 0"
        );
        assert!(caps(2).robots && !caps(2).fsd);
        assert!(caps(8).path_meta && !caps(8).fsd, "independent of FSD");
        assert_eq!(
            caps(63),
            Caps {
                fsd_engage: true,
                ..caps(31)
            }
        );
        assert!(caps(1 | 4 | 32).fsd_engage);
        for without_fsd_cmd in [32, 1 | 32, 4 | 32, 63 & !4] {
            assert!(!caps(without_fsd_cmd).fsd_engage, "{without_fsd_cmd}");
        }
        assert_eq!(
            caps(127),
            Caps {
                fsd_cancel: true,
                ..caps(63)
            }
        );
        assert!(caps(1 | 4 | 64).fsd_cancel);
        for without_fsd_cmd in [64, 1 | 64, 4 | 64, 127 & !4] {
            assert!(!caps(without_fsd_cmd).fsd_cancel, "{without_fsd_cmd}");
        }
        assert_eq!(caps(15 | 1 << 40), caps(15), "reserved bits are ignored");
    }

    fn meta(
        contact: (i16, i16),
        kind: ContactKind,
        safety: Safety,
        track: u8,
        t: u8,
        disagree: u8,
    ) -> DashPathMeta {
        DashPathMeta {
            contact_x_cm: contact.0,
            contact_y_cm: contact.1,
            contact_kind: kind,
            safety,
            contact_track: track,
            contact_t_20ms: t,
            disagree_cm: disagree,
            conf_pct: 255,
        }
    }

    #[test]
    fn path_meta_golden_bytes() {
        let cases = [
            (
                "F4 01 FA 00 02 07 3C 12 FF",
                meta((500, 250), ContactKind::Robot, Safety::None, 7, 60, 18),
            ),
            (
                "00 00 00 00 20 00 00 07 FF",
                meta((0, 0), ContactKind::None, Safety::Steered, 0, 0, 7),
            ),
            (
                "36 01 F3 02 41 00 14 FF FF",
                meta(
                    (310, 755),
                    ContactKind::Structure,
                    Safety::Stopped,
                    0,
                    20,
                    255,
                ),
            ),
            (
                "DB 03 66 00 33 03 94 FE FF",
                meta(
                    (987, 102),
                    ContactKind::Partner,
                    Safety::FallbackPlanner,
                    3,
                    148,
                    254,
                ),
            ),
            (
                "00 00 00 00 00 00 00 FF FF",
                meta((0, 0), ContactKind::None, Safety::None, 0, 0, 255),
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(DashPathMeta::decode(&hex(bytes)), Some(want), "{bytes}");
            assert_eq!(want.encode(), hex(bytes));
        }
        let robot = DashPathMeta::decode(&hex("F4 01 FA 00 02 07 3C 12 FF")).unwrap();
        assert_eq!(robot.contact_point_m(), Some([5.0, 2.5]));
        assert!((robot.contact_after_s().unwrap() - 1.2).abs() < 1e-9);
        assert_eq!(robot.contact_robot_id(), Some(7));
        assert_eq!(robot.disagreement_m(), Some(0.18));
        let structure = DashPathMeta::decode(&hex("36 01 F3 02 41 00 14 FF FF")).unwrap();
        assert_eq!(structure.contact_robot_id(), None);
        assert_eq!(structure.disagreement_m(), None, "255 is unknown");
        let none = DashPathMeta::decode(&hex("00 00 00 00 20 00 00 07 FF")).unwrap();
        assert_eq!(
            (none.contact_point_m(), none.contact_after_s()),
            (None, None)
        );

        let unknown = DashPathMeta::decode(&hex("00 00 00 00 F4 05 00 FF FF")).unwrap();
        assert_eq!(unknown.contact_kind, ContactKind::Unknown(4));
        assert_eq!(unknown.safety, Safety::Unknown(15));
        assert_eq!(
            unknown.contact_robot_id(),
            None,
            "no robot highlighted for an unknown kind"
        );
        assert_eq!(
            Safety::Stopped.stronger(Safety::Unknown(5)),
            Safety::Unknown(5),
            "ranked above STOPPED"
        );
        assert_eq!(Safety::Steered.stronger(Safety::Slowed), Safety::Steered);
        assert_eq!(DashPathMeta::decode(&hex("00 00 00 00 00 00 00 FF")), None);
        assert_eq!(
            DashPathMeta::decode(&hex("00 00 00 00 00 00 00 FF FF 00")),
            None
        );
    }

    #[test]
    fn robot_golden_bytes_and_sentinels() {
        let a = DashRobot::decode(&hex("07 01 D8 04 31 01 0F FD 80 08 5A 02")).unwrap();
        assert_eq!(
            a,
            DashRobot {
                id: 7,
                alliance: Alliance::Red,
                x_cm: 1240,
                y_cm: 305,
                vx_dmps: 15,
                vy_dmps: -3,
                heading_2deg: -128,
                sigma_5cm: 8,
                conf_pct: 90,
                age_ds: 2
            }
        );
        assert_eq!(a.position_m(), [12.4, 3.05]);
        assert_eq!(a.velocity_mps(), Some([1.5, -0.3]));
        assert_eq!(a.heading_rad(), None, "no heading");
        assert!((a.sigma_m() - 0.4).abs() < 1e-9 && !a.sigma_saturated());
        assert_eq!(a.confidence(), Some(0.9));
        assert!((a.age_s() - 0.2).abs() < 1e-9);

        let b = DashRobot::decode(&hex("0C 02 00 00 2A 03 80 80 A6 FF 23 FF")).unwrap();
        assert_eq!(
            (b.id, b.alliance, b.position_m()),
            (12, Alliance::Blue, [0.0, 8.1])
        );
        assert_eq!(b.velocity_mps(), None, "velocity unknown");
        assert!(
            (b.heading_rad().unwrap() - (-180f64).to_radians()).abs() < 1e-9,
            "179 deg is -90 steps"
        );
        assert!(b.sigma_saturated() && (b.sigma_m() - 12.75).abs() < 1e-9);
        assert_eq!(b.confidence(), Some(0.35));
        assert!(b.age_saturated() && (b.age_s() - 25.5).abs() < 1e-9);

        let c = DashRobot::decode(&hex("C8 00 FB FF 90 01 81 00 D3 02 64 00")).unwrap();
        assert_eq!(
            (c.id, c.alliance, c.position_m()),
            (200, Alliance::Unknown, [-0.05, 4.0])
        );
        assert_eq!(
            c.velocity_mps(),
            Some([-12.7, 0.0]),
            "clamped, never read as unknown"
        );
        assert!((c.heading_rad().unwrap() - (-90f64).to_radians()).abs() < 1e-9);
        assert_eq!(
            (c.sigma_5cm, c.confidence(), c.age_s()),
            (2, Some(1.0), 0.0)
        );
        for (r, bytes) in [
            (a, "07 01 D8 04 31 01 0F FD 80 08 5A 02"),
            (b, "0C 02 00 00 2A 03 80 80 A6 FF 23 FF"),
            (c, "C8 00 FB FF 90 01 81 00 D3 02 64 00"),
        ] {
            assert_eq!(r.encode(), hex(bytes));
        }

        let odd = DashRobot {
            alliance: Alliance::from_wire(3),
            vx_dmps: -128,
            vy_dmps: 5,
            heading_2deg: 90,
            conf_pct: 101,
            ..a
        };
        let odd = DashRobot::decode(&odd.encode()).unwrap();
        assert_eq!(odd.alliance, Alliance::Other(3), "drawn neutral grey");
        assert_eq!(odd.velocity_mps(), None, "-128 on one component is unknown");
        assert_eq!(odd.heading_rad(), None, "outside -90 to 89");
        assert_eq!(odd.confidence(), None, "above 100 is unknown");
        assert_eq!(
            DashRobot::decode(&hex("07 01 D8 04 31 01 0F FD 80 08 5A")),
            None
        );
    }

    #[test]
    fn robots_arrays_hold_0_to_8() {
        assert_eq!(
            decode_robots(&[]),
            Some(Vec::new()),
            "perception runs, tracks nobody"
        );
        let one = hex("07 01 D8 04 31 01 0F FD 80 08 5A 02");
        let eight: Vec<u8> = one.iter().copied().cycle().take(12 * 8).collect();
        assert_eq!(decode_robots(&eight).unwrap().len(), 8);
        let nine: Vec<u8> = one.iter().copied().cycle().take(12 * 9).collect();
        assert_eq!(
            decode_robots(&nine),
            None,
            "more than 8 is a contract fault"
        );
        assert_eq!(decode_robots(&one[..11]), None);
        assert_eq!(decode_robots(&eight[..13]), None);
        let robots = decode_robots(&eight).unwrap();
        assert_eq!(encode_robots(&robots), eight);
    }

    fn fsd(
        status: FsdStatus,
        trip: Trip,
        offense: i8,
        x: i16,
        y: i16,
        h: i16,
        ended: EndReason,
    ) -> DashFsd {
        DashFsd {
            status,
            trip,
            offense,
            x_cm: x,
            y_cm: y,
            heading_mrad: h,
            ended,
        }
    }

    #[test]
    fn fsd_golden_bytes() {
        use EndReason as E;
        use FsdStatus as S;
        use Trip as T;
        const NO: i16 = NO_HEADING_MRAD;
        let cases = [
            (
                "00 00 00 00 00 00 00 80 00",
                fsd(S::None, T::None, 0, 0, 0, NO, E::None),
            ),
            (
                "01 00 00 00 00 00 00 80 00",
                fsd(S::Driving, T::None, 0, 0, 0, NO, E::None),
            ),
            (
                "11 00 D8 04 31 01 00 80 00",
                fsd(S::Driving, T::Errand, 0, 1240, 305, NO, E::None),
            ),
            (
                "21 3C D8 04 31 01 23 06 00",
                fsd(S::Driving, T::GotoThenStop, 60, 1240, 305, 1571, E::None),
            ),
            (
                "12 9C DC 05 58 02 00 80 00",
                fsd(S::Arrived, T::Errand, -100, 1500, 600, NO, E::None),
            ),
            (
                "01 9C 00 00 00 00 00 80 00",
                fsd(S::Driving, T::None, -100, 0, 0, NO, E::None),
            ),
            (
                "22 3C D8 04 31 01 23 06 05",
                fsd(S::Arrived, T::GotoThenStop, 60, 1240, 305, 1571, E::Reached),
            ),
            (
                "00 3C 00 00 00 00 00 80 05",
                fsd(S::None, T::None, 60, 0, 0, NO, E::Reached),
            ),
            (
                "23 00 2C 01 EE 02 DD F9 00",
                fsd(S::Unreachable, T::GotoThenStop, 0, 300, 750, -1571, E::None),
            ),
            (
                "00 00 00 00 00 00 00 80 03",
                fsd(S::None, T::None, 0, 0, 0, NO, E::NoRoute),
            ),
            (
                "00 D8 00 00 00 00 00 80 01",
                fsd(S::None, T::None, -40, 0, 0, NO, E::DriverTakeover),
            ),
            (
                "00 D8 00 00 00 00 00 80 06",
                fsd(S::None, T::None, -40, 0, 0, NO, E::Disabled),
            ),
            (
                "00 3C 00 00 00 00 00 80 07",
                fsd(S::None, T::None, 60, 0, 0, NO, E::SafetyGaveUp),
            ),
            (
                "00 00 00 00 00 00 00 80 08",
                fsd(S::None, T::None, 0, 0, 0, NO, E::Cleared),
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(DashFsd::decode(&hex(bytes)), Some(want), "{bytes}");
            assert_eq!(want.encode(), hex(bytes));
        }
        assert_eq!(
            DashFsd::decode(&hex("00 00 00 00 00 00 00 80 00")),
            Some(DashFsd::START)
        );

        let pin = DashFsd::decode(&hex("21 3C D8 04 31 01 23 06 00")).unwrap();
        let t = pin.target().unwrap();
        assert_eq!((t.x_m, t.y_m), (12.4, 3.05));
        assert!((t.heading_rad.unwrap() - 1.571).abs() < 1e-9);
        assert_eq!(pin.stance(), 60);
        let errand = DashFsd::decode(&hex("11 00 D8 04 31 01 00 80 00")).unwrap();
        assert_eq!(
            errand.target().unwrap().heading_rad,
            None,
            "the robot picks"
        );
        assert_eq!(DashFsd::START.target(), None, "no trip, no pin");

        let odd = DashFsd::decode(&hex("F4 7F 00 00 00 00 10 27 FF")).unwrap();
        assert_eq!(
            (odd.status, odd.trip, odd.ended),
            (S::Unknown(4), T::Unknown(15), E::Unknown(255))
        );
        assert_eq!(odd.stance(), 100, "127 shown clamped");
        assert!(odd.out_of_range());
        assert_eq!(
            odd.target().unwrap().heading_rad,
            Some(f64::from(HEADING_MRAD_MAX) / 1000.0),
            "10000 mrad shown clamped"
        );
        assert!(!pin.out_of_range());
        assert_eq!(DashFsd::decode(&hex("00 00 00 00 00 00 00 80")), None);
    }

    #[test]
    fn end_reasons_rank_and_cue_as_the_spec_says() {
        use EndReason as E;
        assert_eq!(
            E::PRECEDENCE,
            [
                E::Disabled,
                E::DriverTakeover,
                E::InputLost,
                E::SafetyGaveUp,
                E::Cleared,
                E::NoRoute,
                E::GaveUp,
                E::Reached
            ]
        );
        for b in 0..=255u8 {
            assert_eq!(E::from_wire(b).to_wire(), b);
        }
        assert_eq!(E::Disabled.cue(), EndCue::Nothing);
        for e in [E::DriverTakeover, E::Reached, E::Cleared] {
            assert_eq!(e.cue(), EndCue::FallingChime, "{e:?}");
        }
        for e in [
            E::GaveUp,
            E::NoRoute,
            E::InputLost,
            E::SafetyGaveUp,
            E::Unknown(9),
        ] {
            assert_eq!(e.cue(), EndCue::FallingChimeUrgent, "{e:?}");
        }
    }

    #[test]
    fn fsd_status_trip_and_drive_combinations() {
        use DriveState as D;
        use EndReason as E;
        use FsdStatus as S;
        use Trip as T;
        let v = |s, t, e| fsd(s, t, 0, 0, 0, NO_HEADING_MRAD, e);
        for d in DriveState::ALL {
            let fsd = d == D::Fsd;
            assert_eq!(v(S::None, T::None, E::None).conforms_with(d), Some(!fsd));
            assert_eq!(v(S::Driving, T::None, E::None).conforms_with(d), Some(fsd));
            for s in [S::Driving, S::Unreachable] {
                for t in [T::Errand, T::GotoThenStop] {
                    assert_eq!(v(s, t, E::None).conforms_with(d), Some(fsd));
                }
            }
            assert_eq!(
                v(S::Arrived, T::Errand, E::None).conforms_with(d),
                Some(fsd)
            );
            assert_eq!(
                v(S::Arrived, T::GotoThenStop, E::Reached).conforms_with(d),
                Some(d == D::Human)
            );
            assert_eq!(
                v(S::Unreachable, T::None, E::None).conforms_with(d),
                Some(false)
            );
            assert_eq!(
                v(S::Arrived, T::None, E::None).conforms_with(d),
                Some(false)
            );
            assert_eq!(v(S::Unknown(4), T::None, E::None).conforms_with(d), None);
        }
        assert_eq!(
            v(S::Arrived, T::Errand, E::Reached).conforms_with(D::Fsd),
            Some(false)
        );
        assert_eq!(
            v(S::Arrived, T::GotoThenStop, E::None).conforms_with(D::Human),
            Some(false)
        );
    }

    #[test]
    fn hello_needs_six_elements_and_ignores_more() {
        let hello = Hello::decode(&[1, 0, 2027, 0, 123456789, 0]).unwrap();
        assert_eq!((hello.boot_id, hello.has_fsd()), (123456789, false));
        assert!(
            Hello::decode(&[1, 0, 2027, 0, 123456789, 1])
                .unwrap()
                .has_fsd()
        );
        assert!(Hello::decode(&[1, 0, 2027, 0, 7, 3, 9]).unwrap().has_fsd());
        assert_eq!(Hello::decode(&[1, 0, 2027, 0, 123456789]), None);
    }

    #[test]
    fn commands_and_acks_as_the_robot_reads_and_writes_them() {
        let cmd = encode_cmd(123456789, 42, AUTO_SELECT, &["Left".into()]);
        assert_eq!(cmd, ["123456789", "42", "auto.select", "Left"]);
        assert_eq!(
            Cmd::decode(&cmd),
            Some(Cmd {
                boot_id: 123456789,
                nonce: 42,
                name: AUTO_SELECT.into(),
                args: vec!["Left".into()]
            })
        );
        assert_eq!(encode_cmd(1, 2, AUTO_SELECT, &[String::new()])[3], "");
        assert_eq!(Cmd::decode(&["1".into(), "x".into(), "a".into()]), None);
        for (wire, result) in [
            (0, AckResult::Applied),
            (1, AckResult::NotAllowed),
            (2, AckResult::BadArguments),
            (3, AckResult::UnknownCommand),
            (4, AckResult::WrongBootId),
            (5, AckResult::Malformed),
            (6, AckResult::EngageRefused),
            (9, AckResult::Other(9)),
        ] {
            assert_eq!(Ack::decode(&[42, wire]), Some(Ack { nonce: 42, result }));
            assert_eq!(result.to_wire(), wire);
        }
        assert_eq!(Ack::decode(&[42]), None);
    }
}
