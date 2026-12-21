//! The `dash/1.0` wire format: topic names, NT types, struct layouts and their decoders, the
//! hello array and the command and ack arrays (`.specs/robot-telemetry.md`, sections 4, 10, 11).

pub const CORE_MAJOR: i64 = 1;
pub const CORE_MINOR: i64 = 0;

pub const PREFIX: &str = "/dash/";
pub const HELLO: &str = "/dash/hello";
pub const STATE: &str = "/dash/state";
pub const CLOCK: &str = "/dash/clock";
pub const MOTION: &str = "/dash/motion";
pub const PATH: &str = "/dash/path";
pub const AUTO_OPTIONS: &str = "/dash/auto/options";
pub const AUTO_SELECTED: &str = "/dash/auto/selected";
pub const ACK: &str = "/dash/ack";
pub const CMD: &str = "/dash/cmd";
pub const SCHEMA_PREFIX: &str = "/.schema/struct:Dash";

pub const CMD_TYPE: &str = "string[]";
pub const AUTO_SELECT: &str = "auto.select";

pub const CAP_FSD: i64 = 1;
pub const NO_CLOCK: u16 = 65535;

/// The struct topics: topic, NT type string, payload size (a multiple of it for an array), and the
/// schema the robot publishes at `/.schema/struct:<Name>`.
pub struct StructTopic {
    pub topic: &'static str,
    pub type_str: &'static str,
    pub name: &'static str,
    pub size: usize,
    pub schema: &'static str,
}

pub const STRUCTS: [StructTopic; 4] = [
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
        let &[period, running, lo, hi] = b else { return None };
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
    points.iter().flatten().all(|v| v.is_finite()).then_some(points)
}

pub fn encode_path(points: &[[f32; 2]]) -> Vec<u8> {
    points
        .iter()
        .flat_map(|[x, y]| x.to_le_bytes().into_iter().chain(y.to_le_bytes()))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckResult {
    Applied,
    NotAllowed,
    BadArguments,
    UnknownCommand,
    WrongBootId,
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
        assert_eq!(decode_path(&hex("00 00 80 3F 00 00 00 40")), Some(vec![[1.0, 2.0]]));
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
        assert_eq!(DashState::decode(&[99, 1]).unwrap().drive, Drive::Unknown(99));
        assert_eq!(DashState::decode(&[3, 7]).unwrap().is_red, None);
        assert_eq!(DashState::decode(&[3]), None);
        assert_eq!(DashState::decode(&[3, 1, 0]), None);

        assert_eq!(DashClock::decode(&[0, 0, 0xFF, 0xFF]), Some(DashClock::NONE));
        assert!(!DashClock::NONE.has_clock());
        let auto = DashClock {
            period: Period::Auto,
            running: true,
            remaining_s: 15,
        };
        assert_eq!(auto.encode(), vec![1, 1, 15, 0]);
        assert_eq!(DashClock::decode(&auto.encode()), Some(auto));
        assert_eq!(DashClock::decode(&[2, 0, 0x2C, 0x01]).unwrap().remaining_s, 300);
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

        let path: Vec<[f32; 2]> = (0..16).map(|k| [k as f32 * 0.25, 4.0 - k as f32 * 0.1]).collect();
        let bytes = encode_path(&path);
        assert_eq!(bytes.len(), 128);
        assert_eq!(decode_path(&bytes), Some(path));
        assert_eq!(decode_path(&[]), Some(Vec::new()), "planner running, no plan");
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
        assert!(!same_schema("float x;float y", "float x;double y"));
        assert_eq!(struct_topic(PATH).unwrap().type_str, "struct:DashPathPoint[]");
    }

    #[test]
    fn hello_needs_six_elements_and_ignores_more() {
        let hello = Hello::decode(&[1, 0, 2027, 0, 123456789, 0]).unwrap();
        assert_eq!((hello.boot_id, hello.has_fsd()), (123456789, false));
        assert!(Hello::decode(&[1, 0, 2027, 0, 123456789, 1]).unwrap().has_fsd());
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
            (9, AckResult::Other(9)),
        ] {
            assert_eq!(Ack::decode(&[42, wire]), Some(Ack { nonce: 42, result }));
            assert_eq!(result.to_wire(), wire);
        }
        assert_eq!(Ack::decode(&[42]), None);
    }
}
