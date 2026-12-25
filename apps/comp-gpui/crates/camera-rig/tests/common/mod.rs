#![allow(dead_code)]

use std::f64::consts::PI;

use camera_rig::{CameraRig, CameraView, Mode, RigInput, RobotPose};
use dash_core::field::{Vec3, frame, wrap};

pub const AI_BLUE: [f64; 3] = [
    0x1a as f64 / 255.0,
    0x73 as f64 / 255.0,
    0xff as f64 / 255.0,
];
pub const HUMAN_GRAY: [f64; 3] = [
    0xa3 as f64 / 255.0,
    0xa7 as f64 / 255.0,
    0xad as f64 / 255.0,
];
pub const DRIVING_MODES: [Mode; 2] = [Mode::Human, Mode::Ai];
pub const MODES: [Mode; 3] = [Mode::Human, Mode::Ai, Mode::Parked];

pub fn pose(x: f64, y: f64, heading: f64) -> RobotPose {
    RobotPose { x, y, heading }
}

pub fn input(mode: Mode, p: RobotPose) -> RigInput {
    RigInput {
        pose: Some(p),
        pose_trusted: true,
        is_red: Some(false),
        mode,
    }
}

pub struct Sim {
    pub rig: CameraRig,
    pub dt: f64,
    pub view: CameraView,
}

impl Sim {
    pub fn new(fps: f64, start: RigInput) -> Self {
        let mut rig = CameraRig::default();
        let view = rig.advance(0.0, &start);
        Self {
            rig,
            dt: 1.0 / fps,
            view,
        }
    }

    pub fn frame(&mut self, i: RigInput) -> CameraView {
        self.view = self.rig.advance(self.dt, &i);
        self.view
    }

    /// `at` is given the time since the start of this run.
    pub fn run(&mut self, seconds: f64, at: impl Fn(f64) -> RigInput) -> Vec<CameraView> {
        let frames = (seconds / self.dt).round() as usize;
        (1..=frames)
            .map(|n| self.frame(at(n as f64 * self.dt)))
            .collect()
    }

    pub fn hold(&mut self, seconds: f64, i: RigInput) -> Vec<CameraView> {
        self.run(seconds, |_| i)
    }
}

pub fn settled(i: RigInput) -> CameraView {
    Sim::new(60.0, i).view
}

pub fn rotate(q: [f64; 4], v: Vec3) -> Vec3 {
    let [x, y, z, w] = q;
    let cross = |a: Vec3, b: Vec3| {
        Vec3::new(
            a.y * b.z - a.z * b.y,
            a.z * b.x - a.x * b.z,
            a.x * b.y - a.y * b.x,
        )
    };
    let u = Vec3::new(x, y, z);
    let c = cross(u, v);
    let t = Vec3::new(2.0 * c.x, 2.0 * c.y, 2.0 * c.z);
    let d = cross(u, t);
    Vec3::new(
        v.x + w * t.x + d.x,
        v.y + w * t.y + d.y,
        v.z + w * t.z + d.z,
    )
}

pub fn looking(v: &CameraView) -> Vec3 {
    rotate(v.rotation, Vec3::new(0.0, 0.0, -1.0))
}

pub fn angle_between(a: &CameraView, b: &CameraView) -> f64 {
    let dot: f64 = (0..4).map(|i| a.rotation[i] * b.rotation[i]).sum();
    let diff: f64 = (0..4)
        .map(|i| (a.rotation[i] - dot.signum() * b.rotation[i]).powi(2))
        .sum();
    4.0 * (diff.sqrt() / 2.0).min(1.0).asin()
}

/// The way the camera faces along the ground, as a field heading.
pub fn camera_heading(v: &CameraView) -> f64 {
    let f = looking(v);
    f.z.atan2(-f.x)
}

pub fn turn(a: &CameraView, b: &CameraView) -> f64 {
    wrap(camera_heading(b) - camera_heading(a), -PI, PI)
}

/// How far the camera aims past the robot, and to its right, as the camera sees it.
pub fn robot_to_target(v: &CameraView) -> (f64, f64) {
    let pose = v.robot.unwrap();
    let robot = frame::to_world(pose.x, pose.y);
    let (x, z) = (v.target.x - robot.x, v.target.z - robot.z);
    let f = looking(v);
    let length = f.x.hypot(f.z);
    let (fx, fz) = (f.x / length, f.z / length);
    (x * fx + z * fz, z * fx - x * fz)
}

#[track_caller]
pub fn assert_same_view(a: &CameraView, b: &CameraView, meters: f64, radians: f64, what: &str) {
    let distance = a.position.distance_to(b.position);
    assert!(distance <= meters, "{what}: positions {distance} m apart");
    let angle = angle_between(a, b);
    assert!(angle <= radians, "{what}: orientations {angle} rad apart");
    let opacity = (a.field_opacity - b.field_opacity).abs();
    assert!(opacity <= 0.02, "{what}: opacities {opacity} apart");
    assert!((a.fov_y_deg - b.fov_y_deg).abs() <= 0.1, "{what}: fov");
}

/// At 1000 fps, neither the view nor its speed may change abruptly. A 1 cm
/// jump would show as a 10 mm residual.
#[track_caller]
pub fn assert_smooth(views: &[CameraView], what: &str) {
    for (n, w) in views.windows(3).enumerate() {
        let residual = |f: fn(&CameraView) -> f64| (f(&w[2]) - 2.0 * f(&w[1]) + f(&w[0])).abs();
        let position = residual(|v| v.position.x)
            .max(residual(|v| v.position.y))
            .max(residual(|v| v.position.z));
        assert!(
            position < 0.006,
            "{what}: position kicks {position} m at frame {n}"
        );
        let rotation = (angle_between(&w[1], &w[2]) - angle_between(&w[0], &w[1])).abs();
        assert!(
            rotation < 0.0012,
            "{what}: rotation kicks {rotation} rad at frame {n}"
        );
        for step in [
            w[2].field_opacity - w[1].field_opacity,
            w[2].path.opacity - w[1].path.opacity,
            w[2].path.color[0] * w[2].path.opacity - w[1].path.color[0] * w[1].path.opacity,
        ] {
            assert!(
                step.abs() < 0.01,
                "{what}: opacity or color steps {step} at frame {n}"
            );
        }
    }
}

/// How far the camera turns between two frames as it looks: against the field
/// while that shows, against the robot while only the robot does.
pub fn seen_turn(a: &CameraView, b: &CameraView) -> f64 {
    let field = (a.field_opacity + b.field_opacity) / 2.0;
    let heading = |v: &CameraView| v.robot.map_or(0.0, |r| r.heading);
    let against_robot = wrap(turn(a, b) - (heading(b) - heading(a)), -PI, PI);
    field * turn(a, b).abs() + (1.0 - field) * against_robot.abs()
}

pub fn seen_travel(views: &[CameraView]) -> f64 {
    views.windows(2).map(|w| seen_turn(&w[0], &w[1])).sum()
}
