//! A made-up run for the heads-up view, until robot code publishes its drive state and planned
//! path. It only produces the protocol messages real data would, at the rates the robot sends
//! them, and is the same run every time. Its planner predicts the next few seconds as a robot's
//! would, ten times a second and whoever drives: where the robot goes under its current plan, so
//! a new goal or a person taking over shows as a replan.

pub mod fuel;
mod motion;
pub mod others;
pub mod touches;

use std::f64::consts::PI;

use dash_core::field::{Vec3, frame, wrap};
use dash_core::path_ahead;
use protocol::{DriveMode, DriveState, FieldPose, Robots, ToProducer};

use motion::{Curve, Heading, Robot};

pub const SAMPLE_HZ: f64 = 50.0;
pub const DURATION_S: f64 = 36.0;

/// When each part starts, in seconds.
pub const PARTS: [(f64, &str); 15] = [
    (0.0, "parked"),
    (2.0, "parked to human"),
    (3.5, "human"),
    (8.0, "human to ai"),
    (9.5, "ai"),
    (11.0, "ai replans"),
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
const REPLAN: &[[f64; 2]] = &[
    [9.9, 3.3],
    [9.2, 4.6],
    [8.0, 5.0],
    [7.3, 5.9],
    [8.2, 6.5],
    [9.2, 5.8],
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
    prediction: usize,
}

pub struct DriveSim {
    is_red: bool,
    samples: Vec<Sample>,
    /// The first is none.
    predictions: Vec<Vec<[f32; 2]>>,
}

impl DriveSim {
    pub fn new(is_red: bool) -> Self {
        let second_route = Curve::new(SECOND_ROUTE);
        let mut robot = Robot::at(&Curve::new(ROUTE), 0.0);
        let steps = (DURATION_S * SAMPLE_HZ) as usize;
        let every = (SAMPLE_HZ / path_ahead::UPDATE_HZ).round() as usize;
        let mut predictions = vec![Vec::new()];
        let mut prediction = 0;
        let mut mode = DriveMode::Unknown;
        let from_here = |robot: &Robot, through: &[[f64; 2]]| {
            let mut points = vec![robot.position()];
            points.extend_from_slice(through);
            Curve::new(&points)
        };
        let samples = (0..steps)
            .map(|i| {
                let t = i as f64 / SAMPLE_HZ;
                let starts = |at: f64| i == (at * SAMPLE_HZ) as usize;
                if starts(11.0) {
                    robot.take(&from_here(&robot, REPLAN));
                } else if starts(15.0) {
                    robot.take(&from_here(&robot, DETOUR));
                } else if starts(27.0) {
                    robot.take(&second_route);
                }
                let (speed, heading) = commands(t);
                robot.step(speed, heading, 1.0 / SAMPLE_HZ);
                let state = state(t, &robot, is_red);
                if i % every == 0 || state.mode != mode {
                    prediction = match state.mode {
                        DriveMode::Human | DriveMode::Ai => {
                            predictions.push(predict(&robot, speed, is_red));
                            predictions.len() - 1
                        }
                        DriveMode::Parked | DriveMode::Unknown => 0,
                    };
                }
                mode = state.mode;
                Sample { state, prediction }
            })
            .collect();
        Self {
            is_red,
            samples,
            predictions,
        }
    }

    fn sample(&self, t: f64) -> &Sample {
        let index = (t.max(0.0) * SAMPLE_HZ + 1e-6) as usize;
        &self.samples[index.min(self.samples.len() - 1)]
    }

    pub fn state(&self, t: f64) -> DriveState {
        self.sample(t).state
    }

    /// Empty while the robot is parked or its data is lost.
    pub fn planned_path(&self, t: f64) -> &[[f32; 2]] {
        &self.predictions[self.sample(t).prediction]
    }

    /// What changed between two times; everything if `since` is `None`.
    pub fn messages(&self, since: Option<f64>, t: f64) -> Vec<ToProducer> {
        let before = since.map(|since| self.sample(since));
        let now = self.sample(t);
        let mut messages = Vec::new();
        if before.is_none_or(|before| before.prediction != now.prediction) {
            messages.push(ToProducer::PlannedPath {
                points: self.predictions[now.prediction].clone(),
                rolling: true,
            });
        }
        if before.is_none_or(|before| before.state != now.state) {
            messages.push(ToProducer::Drive(now.state));
        }
        messages
    }

    /// The newest `/dash/robots` value published after `since` and by `t`, if there is one: none
    /// while the robot is parked or its data is lost.
    pub fn robots(&self, since: Option<f64>, t: f64) -> Option<Robots> {
        let newest = (t * others::HZ + 1e-6).floor();
        let at = newest / others::HZ;
        if since.is_some_and(|since| (since * others::HZ + 1e-6).floor() >= newest) {
            return None;
        }
        let listed = match self.state(at).mode {
            DriveMode::Human | DriveMode::Ai => others::value(at),
            DriveMode::Parked | DriveMode::Unknown => Vec::new(),
        };
        let listed = listed
            .into_iter()
            .map(|mut robot| {
                let [x, y] = robot.position;
                let pose = for_alliance(x, y, robot.heading.unwrap_or(0.0), self.is_red);
                robot.position = [pose.x, pose.y];
                robot.heading = robot.heading.map(|_| pose.heading);
                if self.is_red {
                    robot.velocity = robot.velocity.map(|[vx, vy]| [-vx, -vy]);
                }
                robot
            })
            .collect();
        Some(others::message(listed, t - at))
    }
}

fn commands(t: f64) -> (f64, Heading) {
    match t {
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
    }
}

/// Where the robot goes in the next few seconds if it keeps to its curve and speed.
fn predict(robot: &Robot, speed: f64, is_red: bool) -> Vec<[f32; 2]> {
    let mut ahead = robot.clone();
    let mut points = vec![ahead.position()];
    let steps = (path_ahead::POINT_EVERY_S * SAMPLE_HZ).round() as usize;
    for _ in 1..path_ahead::POINTS {
        for _ in 0..steps {
            ahead.step(speed, Heading::Hold(ahead.heading), 1.0 / SAMPLE_HZ);
        }
        points.push(ahead.position());
    }
    points
        .into_iter()
        .map(|[x, y]| {
            let p = for_alliance(x, y, 0.0, is_red);
            [p.x as f32, p.y as f32]
        })
        .collect()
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
    fn five_other_robots_come_ten_times_a_second_on_the_field() {
        for is_red in [false, true] {
            let sim = DriveSim::new(is_red);
            let mut values = 0;
            let mut ids = std::collections::BTreeSet::new();
            for i in 0..(DURATION_S * 100.0) as usize {
                let t = i as f64 / 100.0;
                let Some(robots) = sim.robots(Some(t - 0.01), t) else {
                    continue;
                };
                values += 1;
                if !matches!(sim.state(t).mode, DriveMode::Human | DriveMode::Ai) {
                    assert!(robots.robots.is_empty(), "{t}");
                    continue;
                }
                let lost_and_found = (17.0..17.6).contains(&t);
                assert_eq!(robots.robots.len(), 5 - usize::from(lost_and_found), "{t}");
                for robot in &robots.robots {
                    ids.insert(robot.id);
                    let [x, y] = robot.position;
                    assert!(
                        (0.3..16.2).contains(&x) && (0.3..7.8).contains(&y),
                        "{t} {x} {y}"
                    );
                }
            }
            assert_eq!(values, (DURATION_S * others::HZ) as usize);
            assert_eq!(
                ids.into_iter().collect::<Vec<_>>(),
                [11, 12, 13, 14, 15, 21]
            );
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
        assert_eq!(sim.messages(Some(3.08), 3.1).len(), 2);
        assert!(sim.messages(Some(19.5), 20.5).is_empty());
        assert_eq!(sim.messages(Some(26.99), 27.0).len(), 2);
    }

    fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
        (a[0] - b[0]).hypot(a[1] - b[1])
    }

    fn at(sim: &DriveSim, t: f64) -> [f32; 2] {
        let pose = sim.state(t).pose.unwrap();
        [pose.x as f32, pose.y as f32]
    }

    #[test]
    fn the_prediction_is_where_the_robot_then_goes_while_its_plan_holds() {
        for is_red in [false, true] {
            let sim = DriveSim::new(is_red);
            for t in [5.6, 7.9, 15.5, 27.5] {
                let path = sim.planned_path(t);
                assert_eq!(path.len(), path_ahead::POINTS);
                for (k, &point) in path.iter().enumerate() {
                    let then = at(&sim, t + k as f64 * path_ahead::POINT_EVERY_S);
                    assert!(distance(point, then) < 0.01, "{t} {k}: {point:?} {then:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_goal_and_a_takeover_are_replans_from_the_robot() {
        let sim = DriveSim::new(false);
        for (before, after) in [(10.9, 11.0), (14.9, 15.0)] {
            let [old, new] = [before, after].map(|t| sim.planned_path(t));
            assert!(distance(new[0], at(&sim, after)) < 1e-3);
            let ends = distance(old[old.len() - 1], new[new.len() - 1]);
            assert!(ends > 0.5, "{after}: the far ends are {ends} m apart");
        }
    }

    #[test]
    fn it_predicts_ten_times_a_second_while_anyone_drives() {
        let sim = DriveSim::new(false);
        let mut updates = 0;
        for i in 1..sim.samples.len() {
            let t = i as f64 / SAMPLE_HZ;
            let (mode, path) = (sim.state(t).mode, sim.planned_path(t));
            let driven = matches!(mode, DriveMode::Human | DriveMode::Ai);
            assert_eq!(!path.is_empty(), driven, "{t} {mode:?}");
            if sim.samples[i].prediction != sim.samples[i - 1].prediction {
                assert_eq!(i % 5, 0, "{t}");
                updates += 1;
            }
            for pair in path.windows(2) {
                let speed = distance(pair[0], pair[1]) / path_ahead::POINT_EVERY_S as f32;
                assert!(speed < 3.5, "{t}: {speed} m/s");
            }
        }
        assert!(updates > 200, "{updates}");
    }
}
