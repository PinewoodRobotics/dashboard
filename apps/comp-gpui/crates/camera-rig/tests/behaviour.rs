use std::f64::consts::{FRAC_PI_2, PI, TAU};

use camera_rig::{CameraRig, CameraView, Mode, RigInput, RigSettings, RobotPose};
use dash_core::field::{Vec3, frame, wrap};

const AI_BLUE: [f64; 3] = [
    0x1a as f64 / 255.0,
    0x73 as f64 / 255.0,
    0xff as f64 / 255.0,
];
const HUMAN_GRAY: [f64; 3] = [
    0xa3 as f64 / 255.0,
    0xa7 as f64 / 255.0,
    0xad as f64 / 255.0,
];
const DRIVING_MODES: [Mode; 2] = [Mode::Human, Mode::Ai];
const MODES: [Mode; 3] = [Mode::Human, Mode::Ai, Mode::Parked];

fn pose(x: f64, y: f64, heading: f64) -> RobotPose {
    RobotPose { x, y, heading }
}

fn input(mode: Mode, p: RobotPose) -> RigInput {
    RigInput {
        pose: Some(p),
        pose_trusted: true,
        is_red: Some(false),
        mode,
    }
}

struct Sim {
    rig: CameraRig,
    dt: f64,
    view: CameraView,
}

impl Sim {
    fn new(fps: f64, start: RigInput) -> Self {
        let mut rig = CameraRig::default();
        let view = rig.advance(0.0, &start);
        Self {
            rig,
            dt: 1.0 / fps,
            view,
        }
    }

    fn frame(&mut self, i: RigInput) -> CameraView {
        self.view = self.rig.advance(self.dt, &i);
        self.view
    }

    /// `at` is given the time since the start of this run.
    fn run(&mut self, seconds: f64, at: impl Fn(f64) -> RigInput) -> Vec<CameraView> {
        let frames = (seconds / self.dt).round() as usize;
        (1..=frames)
            .map(|n| self.frame(at(n as f64 * self.dt)))
            .collect()
    }

    fn hold(&mut self, seconds: f64, i: RigInput) -> Vec<CameraView> {
        self.run(seconds, |_| i)
    }
}

fn settled(i: RigInput) -> CameraView {
    Sim::new(60.0, i).view
}

fn rotate(q: [f64; 4], v: Vec3) -> Vec3 {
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

fn looking(v: &CameraView) -> Vec3 {
    rotate(v.rotation, Vec3::new(0.0, 0.0, -1.0))
}

fn angle_between(a: &CameraView, b: &CameraView) -> f64 {
    let dot: f64 = (0..4).map(|i| a.rotation[i] * b.rotation[i]).sum();
    let diff: f64 = (0..4)
        .map(|i| (a.rotation[i] - dot.signum() * b.rotation[i]).powi(2))
        .sum();
    4.0 * (diff.sqrt() / 2.0).min(1.0).asin()
}

/// The way the camera faces along the ground, as a field heading.
fn camera_heading(v: &CameraView) -> f64 {
    let f = looking(v);
    f.z.atan2(-f.x)
}

fn turn(a: &CameraView, b: &CameraView) -> f64 {
    wrap(camera_heading(b) - camera_heading(a), -PI, PI)
}

/// How far the camera aims past the robot, and to its right, as the camera sees it.
fn robot_to_target(v: &CameraView) -> (f64, f64) {
    let pose = v.robot.unwrap();
    let robot = frame::to_world(pose.x, pose.y);
    let (x, z) = (v.target.x - robot.x, v.target.z - robot.z);
    let f = looking(v);
    let length = f.x.hypot(f.z);
    let (fx, fz) = (f.x / length, f.z / length);
    (x * fx + z * fz, z * fx - x * fz)
}

#[track_caller]
fn assert_same_view(a: &CameraView, b: &CameraView, meters: f64, radians: f64, what: &str) {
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
fn assert_smooth(views: &[CameraView], what: &str) {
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

#[test]
fn orientation_aims_at_the_target_without_roll() {
    let mut sim = Sim::new(60.0, input(Mode::Parked, pose(3.0, 2.0, 0.7)));
    let mut views = sim.hold(0.5, input(Mode::Ai, pose(3.0, 2.0, 0.7)));
    views.extend(sim.hold(0.5, input(Mode::Human, pose(3.0, 2.0, 0.7))));
    for v in views {
        let d = v.position.distance_to(v.target);
        let want = Vec3::new(
            (v.target.x - v.position.x) / d,
            (v.target.y - v.position.y) / d,
            (v.target.z - v.position.z) / d,
        );
        assert!(looking(&v).distance_to(want) < 1e-9);
        assert!(rotate(v.rotation, Vec3::new(1.0, 0.0, 0.0)).y.abs() < 1e-9);
        assert!(rotate(v.rotation, Vec3::new(0.0, 1.0, 0.0)).y > 0.0);
        assert!(v.position.y > 0.0);
    }
}

#[test]
fn human_view_faces_away_from_the_drivers_wall_at_any_robot_heading() {
    for heading in [-3.0, -1.0, 0.0, 2.0, PI] {
        for (is_red, away) in [(false, 0.0), (true, PI)] {
            let v = settled(RigInput {
                is_red: Some(is_red),
                ..input(Mode::Human, pose(8.0, 3.0, heading))
            });
            assert!(wrap(camera_heading(&v) - away, -PI, PI).abs() < 1e-9);
            assert_eq!(v.field_opacity, 1.0);
        }
    }
}

#[test]
fn red_and_blue_drivers_get_mirrored_views_of_the_same_robot() {
    let p = pose(6.0, 2.5, 1.0);
    let blue = settled(input(Mode::Human, p));
    let red = settled(RigInput {
        is_red: Some(true),
        ..input(Mode::Human, p)
    });
    let robot = frame::to_world(p.x, p.y);
    assert!((blue.position.x - robot.x + (red.position.x - robot.x)).abs() < 1e-9);
    assert!(blue.position.x > robot.x + 3.0, "blue wall is at +X");
    assert!((blue.position.y - red.position.y).abs() < 1e-9);
    assert!((blue.position.z - robot.z).abs() < 1e-9);
    assert!((red.position.z - robot.z).abs() < 1e-9);
}

#[test]
fn human_view_travels_with_the_robot_and_ignores_its_heading() {
    let mut sim = Sim::new(60.0, input(Mode::Human, pose(3.0, 2.0, 0.0)));
    let start = sim.view;
    let views = sim.run(2.0, |t| {
        input(Mode::Human, pose(3.0 + 4.0 * t, 2.0 + t, 8.0 * t))
    });
    for v in &views {
        assert!(angle_between(&start, v) < 1e-6);
        let (ahead, aside) = robot_to_target(v);
        assert!((ahead - RigSettings::default().human.look_ahead).abs() < 1e-9);
        assert!(aside.abs() < 1e-9);
    }
    sim.hold(1.0, input(Mode::Human, pose(11.0, 4.0, 16.0)));
    assert!((start.position.x - sim.view.position.x - 8.0).abs() < 1e-3);
    assert!((sim.view.position.z - start.position.z - 2.0).abs() < 1e-3);
}

#[test]
fn ai_view_settles_behind_the_robot() {
    let mut sim = Sim::new(60.0, input(Mode::Ai, pose(5.0, 4.0, 0.0)));
    for heading in [0.5, 1.5, 3.0, -2.0, 0.0] {
        sim.hold(4.0, input(Mode::Ai, pose(5.0, 4.0, heading)));
        assert!(wrap(camera_heading(&sim.view) - heading, -PI, PI).abs() < 1e-3);
        assert_eq!(sim.view.field_opacity, 1.0);
    }
}

#[test]
fn driving_views_stay_aimed_ahead_of_the_robot_while_they_turn() {
    let p = |t: f64| pose(8.0 + t, 4.0, 1.2 * t);
    let mut sim = Sim::new(120.0, input(Mode::Ai, p(0.0)));
    let mut views = sim.run(1.0, |t| input(Mode::Ai, p(t)));
    views.extend(sim.run(1.0, |t| input(Mode::Human, p(1.0 + t))));
    let (human, ai) = (
        RigSettings::default().human.look_ahead,
        RigSettings::default().ai.look_ahead,
    );
    for v in &views {
        let (ahead, aside) = robot_to_target(v);
        assert!(
            aside.abs() < 1e-9,
            "the robot leaves the middle by {aside} m"
        );
        assert!((human - 1e-9..=ai + 1e-9).contains(&ahead), "{ahead}");
    }
    assert!((robot_to_target(views.last().unwrap()).0 - human).abs() < 0.01);
}

#[test]
fn parked_view_is_the_touchscreen_close_up_at_any_pose() {
    for p in [
        pose(1.0, 1.0, 0.0),
        pose(12.0, 6.0, 2.5),
        pose(8.0, 4.0, -1.2),
    ] {
        let v = settled(input(Mode::Parked, p));
        let robot = frame::to_world(p.x, p.y);
        let rel = Vec3::new(v.position.x - robot.x, v.position.y, v.position.z - robot.z);
        let eye = frame::rotate_y(rel, -frame::yaw(p.heading));
        assert!(
            eye.distance_to(Vec3::new(1.38, 0.45, 1.38)) < 1e-9,
            "{eye:?}"
        );
        assert!((v.target.y - 0.25).abs() < 1e-9);
        assert_eq!(v.fov_y_deg, 50.0);
        assert_eq!(v.field_opacity, 0.0);
        assert_eq!(v.path.opacity, 0.0);
    }
}

#[test]
fn every_mode_change_ends_at_the_same_view_as_starting_there() {
    for from in MODES {
        for to in MODES {
            for is_red in [false, true] {
                let at = |mode| RigInput {
                    is_red: Some(is_red),
                    ..input(mode, pose(6.0, 5.0, 2.2))
                };
                let mut sim = Sim::new(60.0, at(from));
                sim.hold(3.0, at(to));
                let what = format!("{from:?} to {to:?}");
                assert_same_view(&sim.view, &settled(at(to)), 1e-3, 1e-3, &what);
                assert_eq!(sim.view.field_opacity, settled(at(to)).field_opacity);
            }
        }
    }
}

#[test]
fn ai_to_human_takes_about_a_third_of_a_second_and_back_is_slower() {
    let time_to_finish = |from, to| {
        let p = pose(8.0, 4.0, 2.5);
        let end = settled(input(to, p));
        let mut sim = Sim::new(240.0, input(from, p));
        let whole = angle_between(&sim.view, &end);
        let views = sim.hold(3.0, input(to, p));
        let left = views
            .iter()
            .rposition(|v| angle_between(v, &end) > whole * 0.02)
            .unwrap();
        (left + 1) as f64 / 240.0
    };
    let quick = time_to_finish(Mode::Ai, Mode::Human);
    assert!((0.28..=0.40).contains(&quick), "{quick} s");
    let slow = time_to_finish(Mode::Human, Mode::Ai);
    assert!((0.7..=1.2).contains(&slow), "{slow} s");
}

#[test]
fn mode_changes_turn_the_short_way() {
    for is_red in [false, true] {
        for n in -17..=17 {
            let heading = f64::from(n) * 10f64.to_radians();
            for (from, to) in [(Mode::Ai, Mode::Human), (Mode::Human, Mode::Ai)] {
                let at = |mode| RigInput {
                    is_red: Some(is_red),
                    ..input(mode, pose(8.0, 4.0, heading))
                };
                let end = settled(at(to));
                let mut sim = Sim::new(120.0, at(from));
                let shortest = turn(&sim.view, &end);
                let mut views = vec![sim.view];
                views.extend(sim.hold(2.5, at(to)));
                let swept: f64 = views.windows(2).map(|w| turn(&w[0], &w[1]).abs()).sum();
                assert!(
                    (swept - shortest.abs()).abs() < 0.01,
                    "red={is_red} {from:?} to {to:?} at {heading}: swept {swept}, shortest {shortest}"
                );
            }
        }
    }
}

#[test]
fn ai_follow_crosses_the_180_degree_wrap_the_short_way() {
    for side in [1.0, -1.0] {
        let before = input(Mode::Ai, pose(8.0, 4.0, side * 175f64.to_radians()));
        let after = input(Mode::Ai, pose(8.0, 4.0, -side * 175f64.to_radians()));
        let mut sim = Sim::new(60.0, before);
        let mut views = vec![sim.view];
        views.extend(sim.hold(3.0, after));
        let swept: f64 = views.windows(2).map(|w| turn(&w[0], &w[1]).abs()).sum();
        assert!((swept - 10f64.to_radians()).abs() < 0.01, "swept {swept}");
    }
}

#[test]
fn mode_changes_can_be_interrupted_at_any_moment() {
    let moving = |mode, t: f64| input(mode, pose(4.0 + 3.0 * t, 2.0 + t, 2.0 + 1.5 * t));
    for from in MODES {
        for to in MODES {
            for then in MODES {
                for interrupt_s in [0.02, 0.1, 0.17, 0.3, 0.6] {
                    let mut sim = Sim::new(1000.0, moving(from, 0.0));
                    let mut views = sim.run(0.5, |t| moving(from, t));
                    views.extend(sim.run(interrupt_s, |t| moving(to, 0.5 + t)));
                    views.extend(sim.run(0.6, |t| moving(then, 0.5 + interrupt_s + t)));
                    let what = format!("{from:?}, {to:?} for {interrupt_s} s, {then:?}");
                    // The robot itself starts moving abruptly in the first frames.
                    assert_smooth(&views[300..], &what);
                }
            }
        }
    }
}

#[test]
fn rapid_mode_flapping_stays_smooth_and_recovers() {
    let p = pose(8.0, 4.0, 3.0);
    let mut sim = Sim::new(1000.0, input(Mode::Human, p));
    let mut views = Vec::new();
    for n in 0..60 {
        views.extend(sim.hold(0.03, input(MODES[n % 3], p)));
    }
    assert_smooth(&views, "flapping");
    sim.hold(3.0, input(Mode::Human, p));
    assert_same_view(
        &sim.view,
        &settled(input(Mode::Human, p)),
        1e-3,
        1e-3,
        "after",
    );
}

#[test]
fn a_robot_spinning_in_place_does_not_whip_the_ai_view() {
    for rate in [6.0, 10.0, -10.0, 15.0] {
        let mut sim = Sim::new(60.0, input(Mode::Ai, pose(8.0, 4.0, 0.0)));
        let spin = |t: f64| input(Mode::Ai, pose(8.0, 4.0, wrap(rate * t, -PI, PI)));
        let start = sim.view;
        let views = sim.run(5.0, spin);
        let widest = views
            .iter()
            .map(|v| angle_between(&start, v))
            .fold(0.0, f64::max);
        assert!(
            widest < 12f64.to_radians(),
            "{rate} rad/s moved the view {widest} rad"
        );

        let end = wrap(rate * 5.0, -PI, PI);
        sim.hold(4.0, input(Mode::Ai, pose(8.0, 4.0, end)));
        assert!(
            wrap(camera_heading(&sim.view) - end, -PI, PI).abs() < 1e-3,
            "settles behind the robot once the spin ends"
        );
    }
}

#[test]
fn the_ai_view_never_turns_faster_than_its_limit_or_rocks_back() {
    let limit = RigSettings::default().chase_max_rate;
    for rate in [1.0, 2.0, 2.5, 3.0, 3.5, 4.0, 8.0] {
        let mut sim = Sim::new(120.0, input(Mode::Ai, pose(8.0, 4.0, 0.0)));
        let views = sim.run(8.0, |t| input(Mode::Ai, pose(8.0, 4.0, rate * t)));
        let turns: Vec<f64> = views
            .windows(2)
            .map(|w| turn(&w[0], &w[1]) * 120.0)
            .collect();
        let fastest = turns.iter().fold(0.0f64, |a, b| a.max(b.abs()));
        assert!(
            fastest <= limit + 1e-6,
            "{rate} rad/s spin: view turns {fastest} rad/s"
        );
        let backwards: f64 = turns.iter().map(|r| (-r).max(0.0) / 120.0).sum();
        assert!(
            backwards < 0.05,
            "{rate} rad/s spin: view rocks back {backwards} rad"
        );
    }
}

#[test]
fn the_ai_view_keeps_up_with_an_ordinary_turn() {
    let mut sim = Sim::new(60.0, input(Mode::Ai, pose(8.0, 4.0, 0.0)));
    let views = sim.run(6.0, |t| input(Mode::Ai, pose(8.0, 4.0, 1.5 * t)));
    for (n, v) in views.iter().enumerate() {
        let heading = 1.5 * (n + 1) as f64 / 60.0;
        let lag = wrap(heading - camera_heading(v), -PI, PI).abs();
        assert!(lag < 40f64.to_radians(), "lags {lag} rad");
    }
}

#[test]
fn mode_changes_during_a_spin_are_smooth_and_settle() {
    let spin = |mode, t: f64| input(mode, pose(8.0, 4.0, 10.0 * t));
    for from in MODES {
        for to in DRIVING_MODES {
            for start_s in [0.5, 0.63, 0.77] {
                let mut sim = Sim::new(1000.0, spin(from, 0.0));
                let mut views = sim.run(start_s, |t| spin(from, t));
                views.extend(sim.run(1.5, |t| spin(to, start_s + t)));
                assert_smooth(&views[300..], &format!("{from:?} to {to:?} in a spin"));
                let late = &views[views.len() - 300..];
                let drift = angle_between(&late[0], &late[299]);
                assert!(
                    drift < 0.1,
                    "{from:?} to {to:?}: still turning, {drift} rad"
                );
            }
        }
    }
    let mut sim = Sim::new(1000.0, spin(Mode::Ai, 0.0));
    let mut views = sim.run(0.6, |t| spin(Mode::Ai, t));
    views.extend(sim.run(1.5, |t| spin(Mode::Parked, 0.6 + t)));
    assert_smooth(&views[300..], "Ai to Parked in a spin");
}

#[test]
fn an_odometry_reset_keeps_the_robot_framed_and_the_view_level() {
    for mode in DRIVING_MODES {
        let old = pose(13.0, 6.0, 1.0);
        let new = pose(1.5, 2.0, -2.0);
        let mut sim = Sim::new(60.0, input(mode, old));
        sim.hold(0.5, input(mode, old));
        let before = sim.view;
        let after = sim.frame(input(mode, new));
        assert!(turn(&before, &after).abs() < 0.05, "{mode:?}: no snap turn");
        assert_eq!(after.robot, Some(new));
        let (ahead, aside) = robot_to_target(&after);
        let wanted = match mode {
            Mode::Ai => RigSettings::default().ai.look_ahead,
            _ => RigSettings::default().human.look_ahead,
        };
        assert!((ahead - wanted).abs() < 1e-6 && aside.abs() < 1e-6);
        sim.hold(4.0, input(mode, new));
        assert_same_view(&sim.view, &settled(input(mode, new)), 1e-3, 1e-3, "settled");
    }
}

#[test]
fn an_odometry_reset_is_invisible_in_the_parked_view() {
    let robot_frame = |v: &CameraView| {
        let r = v.robot.unwrap();
        let w = frame::to_world(r.x, r.y);
        let rel = Vec3::new(v.position.x - w.x, v.position.y, v.position.z - w.z);
        frame::rotate_y(rel, -frame::yaw(r.heading))
    };
    let mut sim = Sim::new(60.0, input(Mode::Parked, pose(13.0, 6.0, 1.0)));
    let before = robot_frame(&sim.view);
    for p in [
        pose(0.0, 0.0, 0.0),
        pose(0.3, 0.0, 2.0),
        pose(9.0, 4.0, -3.0),
    ] {
        for v in sim.hold(0.5, input(Mode::Parked, p)) {
            assert!(robot_frame(&v).distance_to(before) < 1e-9);
        }
    }
}

#[test]
fn driving_off_after_a_reset_while_parked_looks_like_any_other_start() {
    let eye = |v: &CameraView| {
        let r = v.robot.unwrap();
        let w = frame::to_world(r.x, r.y);
        let rel = Vec3::new(v.position.x - w.x, v.position.y, v.position.z - w.z);
        frame::rotate_y(rel, -frame::yaw(r.heading))
    };
    let old = pose(13.0, 6.0, 1.0);
    let new = pose(1.5, 2.0, -2.0);
    let mut plain = Sim::new(60.0, input(Mode::Parked, new));
    let mut reset = Sim::new(60.0, input(Mode::Parked, old));
    for sim in [&mut plain, &mut reset] {
        sim.hold(0.1, input(Mode::Parked, new));
    }
    for _ in 0..60 {
        let a = plain.frame(input(Mode::Ai, new));
        let b = reset.frame(input(Mode::Ai, new));
        assert!(eye(&a).distance_to(eye(&b)) < 1e-6);
    }
}

#[test]
fn an_odometry_reset_during_a_mode_change_does_not_turn_the_view_abruptly() {
    for (from, to) in [(Mode::Human, Mode::Parked), (Mode::Ai, Mode::Human)] {
        let old = pose(13.0, 6.0, 1.0);
        let new = pose(1.5, 2.0, -2.0);
        let mut sim = Sim::new(1000.0, input(from, old));
        sim.hold(0.05, input(to, old));
        let before = sim.view;
        assert!(before.field_opacity > 0.5);
        let after = sim.frame(input(to, new));
        assert!(angle_between(&before, &after) < 0.03, "{from:?} to {to:?}");
        assert!((before.field_opacity - after.field_opacity).abs() < 0.01);
        sim.hold(3.0, input(to, new));
        assert_same_view(&sim.view, &settled(input(to, new)), 1e-3, 1e-3, "settled");
    }
}

#[test]
fn a_missing_or_untrusted_pose_holds_the_view() {
    for mode in MODES {
        let p = pose(5.0, 3.0, 0.8);
        let untrusted = RigInput {
            pose_trusted: false,
            ..input(mode, pose(0.0, 0.0, 0.0))
        };
        let missing = RigInput {
            pose: None,
            ..input(mode, p)
        };
        let garbage = input(mode, pose(f64::NAN, 3.0, 0.8));
        for lost in [missing, untrusted, garbage] {
            let mut sim = Sim::new(60.0, input(mode, p));
            let before = sim.view;
            for v in sim.hold(5.0, lost) {
                assert_same_view(&before, &v, 1e-9, 1e-9, "held");
                assert_eq!(v.robot, Some(p));
            }
        }
    }
}

#[test]
fn a_returning_pose_glides_back_into_view() {
    for mode in DRIVING_MODES {
        for (x, y, heading) in [(5.6, 3.0, 1.0), (9.0, 5.0, -2.5)] {
            let p = pose(5.0, 3.0, 0.8);
            let back = pose(x, y, heading);
            let lost = RigInput {
                pose: None,
                ..input(mode, p)
            };
            let mut sim = Sim::new(1000.0, input(mode, p));
            let mut views = sim.hold(1.0, lost);
            views.extend(sim.hold(1.0, input(mode, back)));
            assert_smooth(&views, &format!("{mode:?} returning to {back:?}"));
            sim.hold(3.0, input(mode, back));
            assert_same_view(
                &sim.view,
                &settled(input(mode, back)),
                1e-3,
                1e-3,
                "settled",
            );
        }
    }
}

#[test]
fn a_few_dropped_samples_do_not_disturb_a_moving_view() {
    let drive = |t: f64| input(Mode::Human, pose(3.0 + 4.0 * t, 4.0, 0.0));
    let mut clean = Sim::new(60.0, drive(0.0));
    let mut lossy = Sim::new(60.0, drive(0.0));
    for n in 1..=120 {
        let i = drive(f64::from(n) / 60.0);
        let want = clean.frame(i);
        let got = lossy.frame(RigInput {
            pose: i.pose.filter(|_| n % 10 < 7),
            ..i
        });
        let off = want.position.distance_to(got.position);
        assert!(off < 0.25, "{off} m off at frame {n}");
    }
}

#[test]
fn an_unknown_mode_holds_the_view_and_still_tracks_the_robot() {
    for mode in MODES {
        let p = pose(5.0, 3.0, 0.8);
        let mut sim = Sim::new(60.0, input(mode, p));
        let before = sim.view;
        for v in sim.hold(3.0, input(Mode::Unknown, p)) {
            assert_same_view(&before, &v, 1e-9, 1e-9, "held");
        }
        let moved = pose(6.0, 3.5, 0.9);
        sim.hold(3.0, input(Mode::Unknown, moved));
        assert_same_view(
            &sim.view,
            &settled(input(mode, moved)),
            1e-3,
            1e-3,
            "tracking",
        );
    }
}

#[test]
fn a_change_under_way_finishes_when_all_state_is_lost() {
    let p = pose(5.0, 3.0, 2.8);
    let mut sim = Sim::new(1000.0, input(Mode::Ai, p));
    let mut views = sim.hold(0.1, input(Mode::Human, p));
    let lost = RigInput {
        pose: None,
        pose_trusted: false,
        is_red: None,
        mode: Mode::Unknown,
    };
    views.extend(sim.hold(2.0, lost));
    assert_same_view(
        &sim.view,
        &settled(input(Mode::Human, p)),
        1e-3,
        1e-3,
        "finished",
    );
    views.extend(sim.hold(2.0, input(Mode::Ai, p)));
    assert_smooth(&views, "state lost and regained");
    assert_same_view(
        &sim.view,
        &settled(input(Mode::Ai, p)),
        1e-2,
        1e-2,
        "regained",
    );
}

#[test]
fn losing_the_alliance_keeps_the_side_and_learning_it_swings_over() {
    let p = pose(8.0, 4.0, 0.0);
    let side = |is_red| RigInput {
        is_red,
        ..input(Mode::Human, p)
    };
    let mut sim = Sim::new(1000.0, side(Some(true)));
    let red = sim.view;
    for v in sim.hold(2.0, side(None)) {
        assert_same_view(&red, &v, 1e-9, 1e-9, "red side kept");
    }
    let views = sim.hold(2.0, side(Some(false)));
    assert_smooth(&views, "red to blue");
    assert_same_view(&sim.view, &settled(side(Some(false))), 1e-3, 1e-3, "blue");
}

#[test]
fn starting_with_no_data_shows_the_parked_framing_and_no_robot() {
    let nothing = RigInput {
        pose: None,
        pose_trusted: false,
        is_red: None,
        mode: Mode::Unknown,
    };
    let mut sim = Sim::new(60.0, nothing);
    for v in sim.hold(1.0, nothing) {
        assert_eq!(v.field_opacity, 0.0);
        assert_eq!(v.robot, None);
        assert!(v.position.is_finite());
    }
    let p = pose(2.0, 6.0, -1.0);
    let first = sim.frame(input(Mode::Parked, p));
    assert_same_view(
        &first,
        &settled(input(Mode::Parked, p)),
        1e-9,
        1e-9,
        "first pose",
    );
}

#[test]
fn the_field_is_gone_before_the_parked_push_in_gets_close() {
    let p = pose(8.0, 4.0, 1.0);
    let mut sim = Sim::new(120.0, input(Mode::Human, p));
    let distance = |v: &CameraView| v.position.distance_to(v.target);
    let parking = sim.hold(2.0, input(Mode::Parked, p));
    let close = parking.iter().find(|v| distance(v) < 3.0).unwrap();
    assert!(close.field_opacity < 0.02, "{}", close.field_opacity);
    for w in parking.windows(2) {
        assert!(w[1].field_opacity <= w[0].field_opacity);
    }
}

#[test]
fn the_path_is_blue_under_ai_gray_under_human_and_hidden_when_parked() {
    let p = pose(8.0, 4.0, 1.0);
    let mut sim = Sim::new(60.0, input(Mode::Human, p));
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 0.002);
    assert!(near(sim.view.path.color, HUMAN_GRAY));
    assert_eq!(sim.view.path.opacity, 1.0);

    let to_ai = sim.hold(2.0, input(Mode::Ai, p));
    assert!(
        to_ai
            .windows(2)
            .all(|w| w[1].path.color[0] <= w[0].path.color[0])
    );
    assert!(near(sim.view.path.color, AI_BLUE));
    assert_eq!(sim.view.path.opacity, 1.0);

    for v in sim.hold(2.0, input(Mode::Parked, p)) {
        assert!(near(v.path.color, AI_BLUE), "fades out in the color it had");
    }
    assert_eq!(sim.view.path.opacity, 0.0);

    for v in sim.hold(2.0, input(Mode::Human, p)) {
        assert!(near(v.path.color, HUMAN_GRAY), "fades in already gray");
    }
    assert_eq!(sim.view.path.opacity, 1.0);
}

/// Ten seconds covering every mode, a spin, an odometry reset and a link
/// loss, with every event on a frame boundary of all the tested rates.
fn match_script(t: f64) -> RigInput {
    let t = t + 1e-6;
    let mode = match t {
        t if t < 1.0 => Mode::Parked,
        t if t < 3.9 => Mode::Ai,
        t if t < 4.1 => Mode::Human,
        t if t < 4.3 => Mode::Ai,
        t if t < 8.4 => Mode::Human,
        _ => Mode::Parked,
    };
    let (x, y) = if t < 5.9 {
        (3.0 + 1.5 * t, 4.0 + 2.0 * (t * 1.3).sin())
    } else {
        (14.0 - 1.5 * (t - 5.9), 3.0 + (t - 5.9) * 0.5)
    };
    let heading = if t < 2.0 {
        1.2 * t
    } else if t < 3.0 {
        2.4 + 9.0 * (t - 2.0)
    } else {
        11.4 - 0.8 * (t - 3.0)
    };
    RigInput {
        pose_trusted: !(7.0..7.7).contains(&t),
        ..input(mode, pose(x, y, wrap(heading, -PI, PI)))
    }
}

#[test]
fn the_view_is_the_same_at_30_60_and_120_fps() {
    let at_tenths = |fps: f64| -> Vec<CameraView> {
        let mut sim = Sim::new(fps, match_script(0.0));
        let views = sim.run(10.0, match_script);
        let per_tenth = (fps / 10.0) as usize;
        views
            .into_iter()
            .skip(per_tenth - 1)
            .step_by(per_tenth)
            .collect()
    };
    let reference = at_tenths(120.0);
    let mut worst = (0.0f64, 0.0f64, 0.0f64);
    for fps in [30.0, 60.0] {
        let views = at_tenths(fps);
        assert_eq!(views.len(), 100);
        for (a, b) in views.iter().zip(&reference) {
            worst.0 = worst.0.max(a.position.distance_to(b.position));
            worst.1 = worst.1.max(angle_between(a, b));
            worst.2 = worst.2.max((a.field_opacity - b.field_opacity).abs());
        }
    }
    println!("worst difference from 120 fps: {worst:?} (m, rad, opacity)");
    assert!(worst.0 < 0.05, "position differs by {} m", worst.0);
    assert!(worst.1 < 0.02, "orientation differs by {} rad", worst.1);
    assert!(worst.2 < 0.01, "opacity differs by {}", worst.2);
}

#[test]
fn uneven_frame_times_end_up_in_the_same_place() {
    let p = |t: f64| input(Mode::Ai, pose(4.0 + 2.0 * t, 4.0, 0.5 * t));
    let mut even = Sim::new(60.0, p(0.0));
    even.run(3.0, p);
    let mut uneven = Sim::new(60.0, p(0.0));
    let mut t = 0.0;
    for n in 0.. {
        let dt = [0.004, 0.031, 0.0071, 0.0125, 0.05][n % 5];
        if t + dt >= 3.0 {
            break;
        }
        t += dt;
        uneven.view = uneven.rig.advance(dt, &p(t));
    }
    uneven.view = uneven.rig.advance(3.0 - t, &p(3.0));
    assert_same_view(&even.view, &uneven.view, 0.02, 0.01, "uneven");
}

#[test]
fn bad_frame_times_are_harmless() {
    let p = pose(8.0, 4.0, 1.0);
    let mut sim = Sim::new(60.0, input(Mode::Human, p));
    sim.hold(0.1, input(Mode::Ai, p));
    let before = sim.view;
    for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let v = sim.rig.advance(dt, &input(Mode::Ai, p));
        assert_same_view(&before, &v, 1e-9, 1e-9, "no time passed");
    }
    let v = sim.rig.advance(30.0, &input(Mode::Ai, p));
    assert!(v.position.is_finite());
    assert!(angle_between(&before, &v) < TAU / 4.0 + FRAC_PI_2);
    sim.hold(3.0, input(Mode::Ai, p));
    assert_same_view(
        &sim.view,
        &settled(input(Mode::Ai, p)),
        1e-3,
        1e-3,
        "recovers",
    );
}
