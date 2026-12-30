pub mod ring;
pub mod shared_texture;

use std::io::{self, BufRead, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ToHost {
    Surfaces {
        view: u32,
        generation: u32,
        width: u32,
        height: u32,
        ids: Vec<u32>,
    },
    Frame {
        view: u32,
        generation: u32,
        slot: u32,
        seq: u64,
        /// Wall time of the renderer's tick, including waits on the GPU for earlier frames.
        tick_ms: f32,
        /// CPU time the renderer's main thread spent in that tick (all views drawn in it).
        cpu_ms: f32,
        /// From the tick's submit to the fence that follows the copies.
        gpu_ms: f32,
        ready_us: u64,
        /// Stamp of the newest Pointer applied before this frame was drawn, 0 if none yet.
        input_stamp: u64,
    },
    Status {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scene {
    Cube,
    Robot,
    Minimap,
    /// The robot on the field, seen by the camera that follows [`DriveState`].
    HeadsUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriveMode {
    Human,
    Ai,
    Parked,
    /// Not known right now; the view stays as it is.
    Unknown,
}

/// WPILib blue-origin meters and radians.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FieldPose {
    pub x: f64,
    pub y: f64,
    pub heading: f64,
}

/// What the [`Scene::HeadsUp`] views show, as of the newest robot data.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DriveState {
    pub mode: DriveMode,
    pub is_red: Option<bool>,
    pub pose: Option<FieldPose>,
    /// False while `pose` is a stale or invalid leftover.
    pub pose_trusted: bool,
}

impl DriveState {
    pub const UNKNOWN: Self = Self {
        mode: DriveMode::Unknown,
        is_red: None,
        pose: None,
        pose_trusted: false,
    };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ToProducer {
    /// Sizes are device pixels; `scale` is device pixels per logical pixel.
    OpenView {
        view: u32,
        scene: Scene,
        width: u32,
        height: u32,
        scale: f32,
        fps: u32,
        active: bool,
    },
    Resize {
        view: u32,
        width: u32,
        height: u32,
        scale: f32,
    },
    SetActive {
        view: u32,
        active: bool,
    },
    CloseView {
        view: u32,
    },
    Pointer(Pointer),
    Drive(DriveState),
    /// Replaces the planned path: blue-origin meters in driving order, empty for none. A rolling
    /// path is the next few seconds from the robot and is replaced as it drives, so each one
    /// bends into the next; any other is a whole route.
    PlannedPath {
        points: Vec<[f32; 2]>,
        #[serde(default)]
        rolling: bool,
    },
    Ack {
        view: u32,
        generation: u32,
        slot: u32,
        seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        painted: Option<Painted>,
    },
    /// Replaces the other robots on the field.
    Robots(Robots),
    /// Replaces the map of the balls on the field: how many are in each cell of the grid of
    /// `/dash/game/fuel` (dash 1.3), in twentieths. Empty for no map.
    Fuel {
        balls_20th: Vec<u8>,
    },
}

/// The layout of [`Robots`]. A producer draws no robots from a version it does not know.
pub const ROBOTS_VERSION: u32 = 1;

/// The other robots to draw, as `/dash/robots` (dash 1.1) lists them, and how much they show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Robots {
    pub version: u32,
    /// Wall-clock microseconds ([`now_us`]) of the value the positions are for.
    pub at_us: u64,
    /// How far past `at_us` a position may be carried forward by its velocity.
    pub extrapolate_s: f32,
    /// Of the whole set, 0 to 1: it falls while they fade out.
    pub opacity: f32,
    pub robots: Vec<OtherRobot>,
}

impl Robots {
    pub fn none() -> Self {
        Self {
            version: ROBOTS_VERSION,
            at_us: 0,
            extrapolate_s: 0.0,
            opacity: 0.0,
            robots: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bumpers {
    Red,
    Blue,
    /// Not known or not a colour of this game: drawn neutral.
    Unknown,
}

/// A predicted contact with a robot that the HUD points out (section 9.3 of the contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RobotContact {
    /// Likely to draw a foul.
    Robot,
    /// A hard hit on an alliance partner.
    Partner,
}

/// Blue-origin meters, meters per second and radians.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OtherRobot {
    /// A new id is a new robot, never the one that had another id before.
    pub id: u8,
    pub bumpers: Bumpers,
    pub position: [f64; 2],
    pub velocity: Option<[f64; 2]>,
    pub heading: Option<f64>,
    /// 1-sigma position error.
    pub sigma_m: f32,
    /// 0 to 1, `None` if not known.
    pub confidence: Option<f32>,
    /// No camera has seen it for a while.
    pub coasting: bool,
    pub contact: Option<RobotContact>,
}

/// When the host painted the frame it acks, for the producer to time its frames by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Painted {
    /// How long the frame had been ready.
    pub waited_us: u64,
    /// Between refreshes of the display it was painted for, if the host knows.
    pub refresh_us: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerKind {
    Mouse,
    Touch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
    Cancel,
    Wheel,
    Pinch,
}

pub mod buttons {
    pub const NONE: u8 = 0;
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const MIDDLE: u8 = 3;
}

pub mod mods {
    pub const SHIFT: u8 = 1;
    pub const CTRL: u8 = 2;
    pub const ALT: u8 = 4;
    pub const META: u8 = 8;
}

/// One pointer event over a view. Positions are logical pixels from the view's top-left.
/// Mouse events use id 0; touches carry the platform touch id for their whole lifetime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pointer {
    pub view: u32,
    pub kind: PointerKind,
    pub id: u64,
    pub phase: PointerPhase,
    pub x: f32,
    pub y: f32,
    /// One of [`buttons`]; the button that changed for Down/Up.
    pub button: u8,
    /// Bitset of [`mods`].
    pub mods: u8,
    /// Wheel phase: WheelEvent.deltaX/deltaY as Chromium reports them (logical px, positive
    /// scrolls toward the end, 40 px per Cocoa line).
    pub wheel_x: f32,
    pub wheel_y: f32,
    /// Pinch phase: scale factor of this step (1.0 = no change).
    pub magnify: f32,
    /// Host wall-clock microseconds ([`now_us`]) when the event arrived.
    pub stamp: u64,
}

/// Wall-clock microseconds, comparable across the two processes on one machine.
pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

pub fn write_message<T: Serialize>(writer: &mut impl Write, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

pub fn read_message<T: DeserializeOwned>(reader: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_round_trips_as_a_tagged_line() {
        let message = ToProducer::Pointer(Pointer {
            view: 1,
            kind: PointerKind::Touch,
            id: 7,
            phase: PointerPhase::Move,
            x: 10.5,
            y: 20.0,
            button: buttons::NONE,
            mods: mods::SHIFT,
            wheel_x: 0.0,
            wheel_y: 0.0,
            magnify: 1.0,
            stamp: 1_763_000_000_000_000,
        });
        let mut bytes = Vec::new();
        write_message(&mut bytes, &message).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.starts_with(r#"{"type":"Pointer","view":1,"kind":"Touch","id":7,"phase":"Move""#)
        );
        let back: ToProducer = read_message(&mut bytes.as_slice()).unwrap().unwrap();
        let ToProducer::Pointer(pointer) = back else {
            panic!("not a pointer");
        };
        assert_eq!(pointer.stamp, 1_763_000_000_000_000);
    }

    #[test]
    fn robots_round_trip_with_their_version() {
        let message = ToProducer::Robots(Robots {
            version: ROBOTS_VERSION,
            at_us: 1_763_000_000_000_000,
            extrapolate_s: 0.3,
            opacity: 0.5,
            robots: vec![OtherRobot {
                id: 7,
                bumpers: Bumpers::Red,
                position: [3.25, 4.5],
                velocity: Some([1.0, -0.5]),
                heading: None,
                sigma_m: 0.15,
                confidence: Some(0.8),
                coasting: false,
                contact: Some(RobotContact::Partner),
            }],
        });
        let mut bytes = Vec::new();
        write_message(&mut bytes, &message).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.starts_with(r#"{"type":"Robots","version":1,"#),
            "{text}"
        );
        let back: ToProducer = read_message(&mut bytes.as_slice()).unwrap().unwrap();
        let ToProducer::Robots(robots) = back else {
            panic!("not robots");
        };
        let ToProducer::Robots(sent) = message else {
            unreachable!()
        };
        assert_eq!(robots, sent);
    }

    #[test]
    fn a_ball_map_round_trips() {
        let sent = vec![0, 90, 255];
        let mut bytes = Vec::new();
        let message = ToProducer::Fuel {
            balls_20th: sent.clone(),
        };
        write_message(&mut bytes, &message).unwrap();
        let back: ToProducer = read_message(&mut bytes.as_slice()).unwrap().unwrap();
        assert!(matches!(back, ToProducer::Fuel { balls_20th } if balls_20th == sent));
    }

    #[test]
    fn an_ack_without_paint_timing_still_reads() {
        let old = r#"{"type":"Ack","view":1,"generation":2,"slot":3,"seq":4}"#;
        let back: ToProducer = serde_json::from_str(old).unwrap();
        assert!(matches!(
            back,
            ToProducer::Ack {
                seq: 4,
                painted: None,
                ..
            }
        ));

        let painted = Some(Painted {
            waited_us: 5_800,
            refresh_us: Some(8_333),
        });
        let message = ToProducer::Ack {
            view: 1,
            generation: 2,
            slot: 3,
            seq: 4,
            painted,
        };
        let mut bytes = Vec::new();
        write_message(&mut bytes, &message).unwrap();
        let back: ToProducer = read_message(&mut bytes.as_slice()).unwrap().unwrap();
        assert!(matches!(back, ToProducer::Ack { painted: p, .. } if p == painted));
    }
}
