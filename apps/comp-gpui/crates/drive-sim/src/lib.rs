//! A made-up run for the heads-up view, until robot code publishes its mode and planned path. It
//! only produces the protocol messages real data would, at the rate NetworkTables delivers them,
//! and is the same run every time.

mod motion;
pub mod touches;

use std::f64::consts::PI;

use dash_core::field::{Vec3, frame, wrap};
use protocol::{DriveMode, DriveState, FieldPose, ToProducer};

use motion::{Curve, Heading, Robot};

pub const SAMPLE_HZ: f64 = 50.0;
pub const DURATION_S: f64 = 36.0;

/// When each part starts, in seconds.
pub const PARTS: [(f64, &str); 14] = [
    (0.0, "parked"),
    (2.0, "parked to human"),
    (3.5, "human"),
    (8.0, "human to ai"),
    (9.5, "ai"),
    (13.5, "ai spinning"),
    (15.0, "takeover in the spin"),
    (19.0, "data lost"),
    (21.5, "data back"),
    (23.5, "parking"),
    (27.0, "parked to ai"),
    (31.0, "parking"),
    (31.5, "parking interrupted by human"),
    (34.0, "ai for a moment, then human"),
];

const ROUTE: &[[f64; 2]] = &[
    [6.5, 2.0],
    [8.2, 1.6],
    [9.8, 2.5],
    [9.7, 4.5],
    [8.4, 5.8],
    [7.0, 6.0],
    [6.6, 4.7],
    [7.3, 3.0],
    [8.9, 2.0],
    [10.1, 3.0],
    [9.6, 5.0],
    [8.2, 6.4],
    [7.2, 5.4],
    [8.4, 4.2],
];
const DETOUR: &[[f64; 2]] = &[
    [9.9, 4.4],
    [9.0, 2.6],
    [7.4, 2.2],
    [6.7, 3.2],
    [7.4, 5.2],
    [8.6, 4.8],
    [6.9, 4.1],
];
const SECOND_ROUTE: &[[f64; 2]] = &[[6.9, 4.1], [8.6, 3.7], [10.0, 4.8], [9.2, 6.4], [7.2, 6.6]];

struct Sample {
    state: DriveState,
    plan: usize,
}

pub struct DriveSim {
    samples: Vec<Sample>,
    plans: [Vec<[f32; 2]>; 3],
}

impl DriveSim {
    pub fn new(is_red: bool) -> Self {
        let route = Curve::new(ROUTE);
        let second_route = Curve::new(SECOND_ROUTE);
        let mut robot = Robot::at(&route, 0.0);
        let steps = (DURATION_S * SAMPLE_HZ) as usize;
        let samples = (0..steps)
            .map(|i| {
                let t = i as f64 / SAMPLE_HZ;
                let starts = |at: f64| i == (at * SAMPLE_HZ) as usize;
                if starts(15.0) {
                    let mut points = vec![robot.position()];
                    points.extend_from_slice(DETOUR);
                    robot.take(&Curve::new(&points));
                } else if starts(27.0) {
                    robot.take(&second_route);
                }
                let (speed, heading) = match t {
                    ..2.0 => (0.0, Heading::Hold(0.0)),
                    ..5.5 => (1.8, Heading::Hold(0.35)),
                    ..8.0 => (1.6, Heading::Hold(1.4)),
                    ..13.5 => (1.6, Heading::AlongPath),
                    ..15.0 => (0.6, Heading::Spin(6.0)),
                    ..23.3 => (1.6, Heading::Hold(2.6)),
                    ..27.0 => (0.0, Heading::Hold(2.6)),
                    ..31.0 => (1.8, Heading::AlongPath),
                    ..31.5 => (0.6, Heading::AlongPath),
                    _ => (1.1, Heading::AlongPath),
                };
                robot.step(speed, heading, 1.0 / SAMPLE_HZ);
                Sample {
                    state: state(t, &robot, is_red),
                    plan: match t {
                        ..17.0 => 1,
                        ..27.0 => 0,
                        _ => 2,
                    },
                }
            })
            .collect();
        let plan = |curve: &Curve| {
            curve
                .points()
                .map(|[x, y]| {
                    let p = for_alliance(x, y, 0.0, is_red);
                    [p.x as f32, p.y as f32]
                })
                .collect()
        };
        Self {
            samples,
            plans: [Vec::new(), plan(&route), plan(&second_route)],
        }
    }

    fn sample(&self, t: f64) -> &Sample {
        let index = (t.max(0.0) * SAMPLE_HZ + 1e-6) as usize;
        &self.samples[index.min(self.samples.len() - 1)]
    }

    pub fn state(&self, t: f64) -> DriveState {
        self.sample(t).state
    }

    pub fn planned_path(&self, t: f64) -> &[[f32; 2]] {
        &self.plans[self.sample(t).plan]
    }

    /// What changed between two times; everything if `since` is `None`.
    pub fn messages(&self, since: Option<f64>, t: f64) -> Vec<ToProducer> {
        let before = since.map(|since| self.sample(since));
        let now = self.sample(t);
        let mut messages = Vec::new();
        if before.is_none_or(|before| before.plan != now.plan) {
            messages.push(ToProducer::PlannedPath {
                points: self.plans[now.plan].clone(),
            });
        }
        if before.is_none_or(|before| before.state != now.state) {
            messages.push(ToProducer::Drive(now.state));
        }
        messages
    }
}

fn state(t: f64, robot: &Robot, is_red: bool) -> DriveState {
    if (19.0..21.5).contains(&t) {
        return DriveState::UNKNOWN;
    }
    let mode = match t {
        ..2.0 => DriveMode::Parked,
        ..8.0 => DriveMode::Human,
        ..15.0 => DriveMode::Ai,
        ..23.5 => DriveMode::Human,
        ..27.0 => DriveMode::Parked,
        ..31.0 => DriveMode::Ai,
        ..31.5 => DriveMode::Parked,
        ..34.0 => DriveMode::Human,
        ..34.3 => DriveMode::Ai,
        _ => DriveMode::Human,
    };
    let [x, y] = robot.position();
    DriveState {
        mode,
        is_red: Some(is_red),
        pose: Some(for_alliance(x, y, robot.heading, is_red)),
        pose_trusted: true,
    }
}

fn for_alliance(x: f64, y: f64, heading: f64, is_red: bool) -> FieldPose {
    let pose = Vec3::new(x, y, heading);
    let pose = if is_red { frame::flip(pose) } else { pose };
    FieldPose {
        x: pose.x,
        y: pose.y,
        heading: wrap(pose.z, -PI, PI),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poses(sim: &DriveSim) -> Vec<(f64, FieldPose)> {
        (0..sim.samples.len())
            .map(|i| i as f64 / SAMPLE_HZ)
            .filter_map(|t| sim.state(t).pose.map(|pose| (t, pose)))
            .collect()
    }

    #[test]
    fn the_robot_moves_like_one_and_stays_in_the_open_middle() {
        for is_red in [false, true] {
            let poses = poses(&DriveSim::new(is_red));
            for pair in poses.windows(2) {
                let [(t0, a), (t1, b)] = [pair[0], pair[1]];
                let speed = (b.x - a.x).hypot(b.y - a.y) / (t1 - t0);
                assert!(speed < 3.5, "{speed} m/s at {t1}");
                assert!(
                    (6.1..10.5).contains(&b.x) && (0.8..7.3).contains(&b.y),
                    "{t1} {b:?}"
                );
            }
        }
    }

    #[test]
    fn the_takeover_happens_while_the_robot_spins() {
        let sim = DriveSim::new(false);
        let heading = |t: f64| sim.state(t).pose.unwrap().heading;
        assert!(wrap(heading(14.98) - heading(14.78), -PI, PI) / 0.2 > 5.0);
        assert_eq!(sim.state(14.98).mode, DriveMode::Ai);
        assert_eq!(sim.state(15.0).mode, DriveMode::Human);
    }

    #[test]
    fn messages_carry_only_what_changed() {
        let sim = DriveSim::new(false);
        assert_eq!(sim.messages(None, 0.0).len(), 2);
        assert!(sim.messages(Some(3.0), 3.01).is_empty());
        assert_eq!(sim.messages(Some(3.0), 3.02).len(), 1);
        assert!(sim.messages(Some(19.5), 20.5).is_empty());
        assert_eq!(sim.messages(Some(26.99), 27.0).len(), 2);
    }
}
