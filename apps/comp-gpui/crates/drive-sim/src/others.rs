//! Five other robots around the run, as a tracker would list them ten times a second: one of
//! each look the HUD has, and one that is lost and found again under a new id.

use std::f64::consts::{FRAC_PI_2, TAU};

use protocol::{Bumpers, OtherRobot, ROBOTS_VERSION, RobotContact, Robots};

pub const HZ: f64 = 10.0;
pub const EXTRAPOLATE_S: f32 = 0.3;

struct Loop {
    id: u8,
    bumpers: Bumpers,
    center: [f64; 2],
    radius: [f64; 2],
    period_s: f64,
    phase: f64,
    /// Added to the direction it drives in; `None` sends no heading.
    facing: Option<f64>,
    sigma_m: f32,
    confidence: Option<f32>,
    /// While it is not seen.
    coasting: Option<(f64, f64)>,
    contact: Option<(f64, f64, RobotContact)>,
    /// While it is listed.
    listed: (f64, f64),
}

const LOOPS: [Loop; 6] = [
    Loop {
        id: 11,
        bumpers: Bumpers::Red,
        center: [11.2, 3.4],
        radius: [1.1, 1.6],
        period_s: 14.0,
        phase: 0.0,
        facing: Some(0.0),
        sigma_m: 0.06,
        confidence: Some(0.97),
        coasting: None,
        contact: Some((9.5, 13.5, RobotContact::Robot)),
        listed: (0.0, 99.0),
    },
    Loop {
        id: 12,
        bumpers: Bumpers::Red,
        center: [8.6, 7.0],
        radius: [2.2, 0.5],
        period_s: 18.0,
        phase: 1.0,
        facing: None,
        sigma_m: 0.2,
        confidence: Some(0.82),
        coasting: None,
        contact: None,
        listed: (0.0, 17.0),
    },
    Loop {
        id: 21,
        bumpers: Bumpers::Red,
        center: [8.6, 7.0],
        radius: [2.2, 0.5],
        period_s: 18.0,
        phase: 1.0,
        facing: Some(FRAC_PI_2),
        sigma_m: 0.35,
        confidence: Some(0.6),
        coasting: None,
        contact: None,
        listed: (17.6, 99.0),
    },
    Loop {
        id: 13,
        bumpers: Bumpers::Blue,
        center: [5.2, 2.6],
        radius: [0.9, 1.3],
        period_s: 11.0,
        phase: 2.0,
        facing: Some(0.4),
        sigma_m: 0.12,
        confidence: Some(0.9),
        coasting: Some((5.0, 8.0)),
        contact: None,
        listed: (0.0, 99.0),
    },
    Loop {
        id: 14,
        bumpers: Bumpers::Unknown,
        center: [12.4, 6.2],
        radius: [0.6, 0.4],
        period_s: 9.0,
        phase: 4.0,
        facing: None,
        sigma_m: 0.6,
        confidence: Some(0.35),
        coasting: None,
        contact: None,
        listed: (0.0, 99.0),
    },
    Loop {
        id: 15,
        bumpers: Bumpers::Blue,
        center: [7.4, 0.9],
        radius: [1.6, 0.3],
        period_s: 16.0,
        phase: 3.0,
        facing: Some(FRAC_PI_2),
        sigma_m: 0.09,
        confidence: None,
        coasting: None,
        contact: Some((26.0, 30.0, RobotContact::Partner)),
        listed: (0.0, 99.0),
    },
];

/// The value published at `t`, in the blue-origin frame of the robot's own alliance, unflipped.
pub fn value(t: f64) -> Vec<OtherRobot> {
    LOOPS
        .iter()
        .filter(|l| (l.listed.0..l.listed.1).contains(&t))
        .map(|l| {
            let angle = TAU * t / l.period_s + l.phase;
            let rate = TAU / l.period_s;
            let (sin, cos) = angle.sin_cos();
            let position = [
                l.center[0] + l.radius[0] * cos,
                l.center[1] + l.radius[1] * sin,
            ];
            let velocity = [-l.radius[0] * rate * sin, l.radius[1] * rate * cos];
            let within = |span: Option<(f64, f64)>| span.is_some_and(|(a, b)| (a..b).contains(&t));
            OtherRobot {
                id: l.id,
                bumpers: l.bumpers,
                position,
                velocity: Some(velocity),
                heading: l
                    .facing
                    .map(|facing| velocity[1].atan2(velocity[0]) + facing),
                sigma_m: l.sigma_m,
                confidence: l.confidence,
                coasting: within(l.coasting),
                contact: l
                    .contact
                    .filter(|&(a, b, _)| (a..b).contains(&t))
                    .map(|(_, _, kind)| kind),
            }
        })
        .collect()
}

/// The message for the value of `t`, which was published `late_s` ago.
pub fn message(robots: Vec<OtherRobot>, late_s: f64) -> Robots {
    Robots {
        version: ROBOTS_VERSION,
        at_us: protocol::now_us().saturating_sub((late_s * 1e6) as u64),
        extrapolate_s: EXTRAPOLATE_S,
        opacity: 1.0,
        robots,
    }
}
