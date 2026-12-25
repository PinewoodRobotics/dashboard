//! Dragging the view. "Original" values come from three.js 0.187 `OrbitControls` with the
//! Electron dashboard's settings and return, run at 60 Hz.

mod common;

use std::f64::consts::PI;

use camera_rig::{FingerId, Mode, PeekInput, RigInput, RigSettings};
use common::*;
use dash_core::field::{frame, wrap};

fn finger(id: u64) -> FingerId {
    FingerId { surface: 1, id }
}

impl Sim {
    fn down(&mut self, id: u64, x: f64, y: f64) {
        let finger = finger(id);
        self.rig.peek(PeekInput::Down { finger, x, y });
    }

    fn slide(&mut self, id: u64, x: f64, y: f64) {
        let finger = finger(id);
        self.rig.peek(PeekInput::Move { finger, x, y });
    }

    fn up(&mut self, id: u64) {
        self.rig.peek(PeekInput::Up { finger: finger(id) });
    }

    /// Finger 1 moves by `(dx, dy)` pixels in `seconds` and stays down.
    fn drag(&mut self, seconds: f64, dx: f64, dy: f64, i: RigInput) {
        self.down(1, 500.0, 300.0);
        let frames = (seconds / self.dt).round() as usize;
        for n in 1..=frames {
            let share = n as f64 / frames as f64;
            self.slide(1, 500.0 + dx * share, 300.0 + dy * share);
            self.frame(i);
        }
    }

    /// Degrees from `home` and the distance in meters.
    fn off(&self, home: &camera_rig::CameraView) -> (f64, f64, f64) {
        let [(yaw, polar, distance), (yaw0, polar0, _)] = [&self.view, home].map(|v| {
            let [x, y, z] = [
                v.position.x - v.target.x,
                v.position.y - v.target.y,
                v.position.z - v.target.z,
            ];
            let distance = v.position.distance_to(v.target);
            (x.atan2(z), (y / distance).acos(), distance)
        });
        (
            wrap(yaw - yaw0, -PI, PI).to_degrees(),
            (polar - polar0).to_degrees(),
            distance,
        )
    }
}

fn parked() -> RigInput {
    input(Mode::Parked, pose(8.0, 4.0, 0.6))
}

/// `(ms after release, original)`; the return may be one 60 Hz frame early, as the original only
/// starts it on the frame after the wait.
#[track_caller]
fn assert_original(
    sim: &mut Sim,
    pick: fn((f64, f64, f64)) -> f64,
    rows: &[(f64, f64)],
    i: RigInput,
) {
    let home = settled(i);
    let (mut now, mut before) = (0.0, pick(sim.off(&home)));
    for &(ms, want) in rows {
        while now < ms - 1e-6 {
            before = pick(sim.off(&home));
            sim.frame(i);
            now += sim.dt * 1000.0;
        }
        let got = pick(sim.off(&home));
        println!("{ms:6.0} ms: original {want:8.2}, rig {got:8.2}");
        let difference = wrap((got - want).to_radians(), -PI, PI).to_degrees().abs();
        let between = (got.min(before) - 0.1..=got.max(before) + 0.1).contains(&want);
        assert!(
            difference < 1.0 || (ms > 1000.0 && between),
            "{got} at {ms} ms, not {want}"
        );
    }
}

/// Where an eased return from `from` at 1000 ms is at `ms`.
fn returning(from: f64, ms: f64) -> f64 {
    let u = ((ms - 1000.0) / 1000.0 / RigSettings::default().peek_return_s).clamp(0.0, 1.0);
    from * (1.0 - u) * (1.0 - u) * (1.0 + 2.0 * u)
}

fn yaw(off: (f64, f64, f64)) -> f64 {
    off.0
}

fn pitch(off: (f64, f64, f64)) -> f64 {
    off.1
}

#[test]
fn a_long_drag_glides_waits_and_returns_like_the_original() {
    let mut sim = Sim::new(60.0, parked());
    sim.drag(0.25, -300.0, 0.0, parked());
    sim.up(1);
    let rows = [
        (0.0, 69.49),
        (50.0, 77.32),
        (100.0, 83.41),
        (200.0, 91.85),
        (300.0, 96.97),
        (500.0, 101.96),
        (750.0, 104.02),
        (1000.0, 104.62),
        (1100.0, returning(104.62, 1100.0)),
        (1200.0, returning(104.62, 1200.0)),
        (1300.0, returning(104.62, 1300.0)),
        (1400.0, returning(104.62, 1400.0)),
        (1600.0, 0.0),
    ];
    assert_original(&mut sim, yaw, &rows, parked());
    assert_eq!(sim.view, settled(parked()));
}

#[test]
fn a_flick_within_one_frame_matches_the_original_once_it_glides() {
    let mut sim = Sim::new(60.0, parked());
    sim.drag(1.0 / 60.0, -100.0, 0.0, parked());
    sim.up(1);
    let rows = [
        (200.0, 24.07),
        (500.0, 32.53),
        (1000.0, 34.75),
        (1600.0, 0.0),
    ];
    assert_original(&mut sim, yaw, &rows, parked());
}

#[test]
fn dragging_down_raises_the_camera_and_up_stretches_past_the_floors_limit_and_back() {
    let mut sim = Sim::new(60.0, parked());
    sim.drag(10.0 / 60.0, 0.0, 100.0, parked());
    sim.up(1);
    let rows = [
        (0.0, -19.33),
        (200.0, -29.21),
        (1000.0, -34.85),
        (1600.0, 0.0),
    ];
    assert_original(&mut sim, pitch, &rows, parked());

    let home = settled(parked());
    let mut sim = Sim::new(60.0, parked());
    sim.drag(10.0 / 60.0, 0.0, -100.0, parked());
    let s = RigSettings::default();
    let limit = (s.peek_polar[1] - s.parked.polar).max(0.0).to_degrees();
    let stretched = pitch(sim.off(&home)) - limit;
    assert!(
        stretched > 0.3 && stretched < s.peek_stretch.to_degrees(),
        "{stretched}"
    );
    sim.up(1);
    let rows = [(400.0, limit), (1000.0, limit), (1600.0, 0.0)];
    assert_original(&mut sim, pitch, &rows, parked());
}

#[test]
fn a_turn_of_more_than_half_a_circle_returns_the_short_way_like_the_original() {
    let mut sim = Sim::new(60.0, parked());
    sim.drag(0.5, -800.0, 0.0, parked());
    sim.up(1);
    let rows = [
        (0.0, -131.40),
        (500.0, -84.57),
        (1000.0, -80.73),
        (1100.0, returning(-80.73, 1100.0)),
        (1300.0, returning(-80.73, 1300.0)),
        (1600.0, 0.0),
    ];
    assert_original(&mut sim, yaw, &rows, parked());
}

#[test]
fn a_touch_during_the_glide_lets_it_finish_and_holds_like_the_original() {
    let home = settled(parked());
    let mut sim = Sim::new(60.0, parked());
    sim.drag(0.25, -300.0, 0.0, parked());
    sim.up(1);
    sim.hold(0.1, parked());
    sim.down(2, 300.0, 100.0);
    sim.hold(0.5, parked());
    assert!((sim.off(&home).0 - 103.10).abs() < 0.3);
    sim.hold(60.0, parked());
    assert!((sim.off(&home).0 - 104.85).abs() < 0.01);
}

#[test]
fn a_touch_during_the_return_stops_it_and_starts_the_wait_over_like_the_original() {
    let home = settled(parked());
    let mut sim = Sim::new(60.0, parked());
    sim.drag(0.25, -300.0, 0.0, parked());
    sim.up(1);
    sim.hold(1.2, parked());
    let caught = sim.off(&home).0;
    assert!((caught - returning(104.62, 1200.0)).abs() < 0.1, "{caught}");
    sim.down(2, 300.0, 100.0);
    sim.hold(0.5, parked());
    assert!((sim.off(&home).0 - caught).abs() < 1e-9);
    sim.up(2);
    sim.hold(1.0, parked());
    assert!((sim.off(&home).0 - caught).abs() < 1e-9);
    sim.hold(0.3, parked());
    assert!((sim.off(&home).0 - caught / 2.0).abs() < 0.1);
    sim.hold(0.3, parked());
    assert_eq!(sim.view, home);
}

#[test]
fn pinching_zooms_at_once_like_the_original() {
    let home = settled(parked());
    let mut sim = Sim::new(60.0, parked());
    assert!((sim.off(&home).2 - 1.9618).abs() < 1e-4);
    sim.down(1, 400.0, 200.0);
    sim.down(2, 600.0, 200.0);
    sim.slide(2, 700.0, 200.0);
    sim.frame(parked());
    assert!((sim.off(&home).2 - 1.4184).abs() < 1e-4);
    assert!(sim.off(&home).0.abs() < 1e-9, "a pinch does not turn");

    sim.up(2);
    sim.frame(parked());
    assert!((sim.off(&home).2 - 1.4184).abs() < 1e-4);
    assert!(sim.off(&home).0.abs() < 1e-9, "lifting one finger");
    sim.slide(1, 300.0, 200.0);
    sim.hold(2.0, parked());
    assert!((sim.off(&home).0 - 34.95).abs() < 0.1, "the other turns");
    sim.up(1);
    sim.hold(1.6, parked());
    assert_eq!(sim.view, home);
}

#[test]
fn the_wheel_zooms_like_the_original() {
    let home = settled(parked());
    let mut sim = Sim::new(60.0, parked());
    for (delta_y, want) in [
        (100.0, 2.0440),
        (-200.0, 1.8830),
        (-6000.0, 0.5),
        (1e5, 4.0),
    ] {
        sim.rig.peek(PeekInput::Wheel { delta_y });
        sim.frame(parked());
        assert!((sim.off(&home).2 - want).abs() < 1e-4, "{want}");
    }
    for scale in [0.0, -1.0, f64::NAN] {
        sim.rig.peek(PeekInput::TrackpadPinch { scale });
    }
    sim.frame(parked());
    assert!((sim.off(&home).2 - 4.0).abs() < 1e-9);
    sim.rig.peek(PeekInput::TrackpadPinch { scale: 1.5 });
    sim.frame(parked());
    assert!(sim.off(&home).2 < 3.5);
    sim.hold(1.7, parked());
    assert_eq!(sim.view, home);
}

#[test]
fn the_motion_is_the_same_at_any_frame_and_touch_rate() {
    let home = settled(parked());
    let after_glide = |fps: f64, touch_hz: f64| {
        let mut sim = Sim::new(fps, parked());
        sim.down(1, 0.0, 0.0);
        let mut touches = 0.0;
        for n in 1..=(fps * 0.3).round() as u32 {
            let t = f64::from(n) / fps;
            while (touches + 1.0) / touch_hz <= t + 1e-9 {
                touches += 1.0;
                sim.slide(1, -1000.0 * touches / touch_hz, 0.0);
            }
            sim.frame(parked());
        }
        sim.up(1);
        sim.hold(0.2, parked());
        sim.off(&home).0
    };
    let reference = after_glide(60.0, 60.0);
    for touch_hz in [60.0, 120.0] {
        for fps in [30.0, 60.0, 120.0, 240.0, 400.0] {
            let got = after_glide(fps, touch_hz);
            // Touches reported less often than frames are drawn arrive late on average.
            assert!(
                (got - reference).abs() < 1.2,
                "{got}, not {reference}, at {fps} fps and {touch_hz} Hz"
            );
        }
    }
}

#[test]
fn every_view_turns_all_the_way_round_any_number_of_times() {
    for dx in [-3090.0, 3090.0] {
        for mode in MODES {
            let i = input(mode, pose(8.0, 4.0, 0.6));
            let mut sim = Sim::new(1000.0, i);
            sim.down(1, 0.0, 0.0);
            let mut views = vec![sim.view];
            for n in 1..=4000 {
                sim.slide(1, dx * f64::from(n.min(3000)) / 3000.0, 0.0);
                views.push(sim.frame(i));
            }
            let turned: f64 = views.windows(2).map(|w| turn(&w[0], &w[1])).sum();
            assert!(
                (turned.abs().to_degrees() - 1080.0).abs() < 0.2,
                "{mode:?}: {}",
                turned.to_degrees()
            );
            for w in views.windows(2) {
                assert!(angle_between(&w[0], &w[1]) < 0.02, "{mode:?}: a jump");
                assert!(w[0].position.distance_to(w[1].position) < 0.05, "{mode:?}");
                assert!(w[1].position.y > w[1].target.y, "{mode:?}: under the floor");
            }
            sim.up(1);
            sim.hold(1.61, i);
            assert_same_view(&sim.view, &settled(i), 1e-9, 1e-9, "returned");
        }
    }
}

/// Finger 1 turns the view by `degrees`, held until the glide is over.
fn turn_by(sim: &mut Sim, degrees: f64, i: RigInput) -> f64 {
    let px = degrees.to_radians() / RigSettings::default().peek_rad_per_px;
    sim.down(1, 0.0, 0.0);
    let mut views = vec![sim.view];
    for n in 1..=2000 {
        sim.slide(1, -px * f64::from(n.min(500)) / 500.0, 0.0);
        views.push(sim.frame(i));
    }
    views.windows(2).map(|w| turn(&w[0], &w[1])).sum()
}

#[test]
fn a_drag_of_350_degrees_returns_10_degrees_the_short_way() {
    for degrees in [350.0, -350.0, 530.0, 710.0] {
        for mode in MODES {
            let i = input(mode, pose(8.0, 4.0, 0.6));
            let mut sim = Sim::new(1000.0, i);
            let dragged = turn_by(&mut sim, degrees, i);
            assert!(
                (dragged.to_degrees() - degrees).abs() < 0.5,
                "{mode:?} {degrees}"
            );
            sim.up(1);
            let mut views = vec![sim.view];
            views.extend(sim.hold(1.7, i));
            let back: f64 = views.windows(2).map(|w| turn(&w[0], &w[1])).sum();
            let short = -wrap(dragged, -PI, PI);
            assert!(
                (back - short).abs() < 1e-3,
                "{mode:?} {degrees}: back {} not {}",
                back.to_degrees(),
                short.to_degrees()
            );
            for w in views.windows(2) {
                assert!(angle_between(&w[0], &w[1]) < 0.02, "{mode:?}: a jump");
            }
            assert_same_view(views.last().unwrap(), &settled(i), 1e-9, 1e-9, "home");
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Lift {
    Before(f64),
    After(f64),
}

#[test]
fn a_change_of_driver_after_a_long_turn_goes_the_short_way() {
    let p = pose(8.0, 4.0, 2.5);
    for from in MODES {
        for to in MODES.into_iter().filter(|to| *to != from) {
            for lift in [
                Lift::After(0.0),
                Lift::After(0.5),
                Lift::Before(0.0),
                Lift::Before(0.05),
                Lift::Before(0.99),
            ] {
                let what = format!("{from:?} to {to:?}, lifted {lift:?}");
                let path = |degrees: f64| {
                    let mut sim = Sim::new(1000.0, input(from, p));
                    turn_by(&mut sim, degrees, input(from, p));
                    let mut views = vec![];
                    match lift {
                        Lift::Before(s) => {
                            sim.up(1);
                            views.extend(sim.hold(s, input(from, p)));
                        }
                        Lift::After(s) => {
                            views.push(sim.frame(input(to, p)));
                            views.extend(sim.hold(s, input(to, p)));
                            sim.up(1);
                        }
                    }
                    views.extend(sim.hold(3.0, input(to, p)));
                    assert_smooth(&views, &what);
                    assert_same_view(
                        views.last().unwrap(),
                        &settled(input(to, p)),
                        1e-3,
                        1e-3,
                        &what,
                    );
                    views
                        .windows(2)
                        .map(|w| angle_between(&w[0], &w[1]))
                        .sum::<f64>()
                };
                let (long, short) = (path(350.0), path(-10.0));
                assert!(
                    (long - short).abs() < 0.01,
                    "{what}: {long} rad against {short}"
                );
            }
        }
    }
}

#[test]
fn a_held_finger_keeps_the_view_turned_for_as_long_as_it_is_down() {
    for mode in MODES {
        let i = input(mode, pose(8.0, 4.0, 0.6));
        let mut sim = Sim::new(60.0, i);
        sim.drag(0.25, 150.0, 20.0, i);
        let held = *sim.hold(3.0, i).last().unwrap();
        for v in sim.hold(60.0, i) {
            assert_same_view(&held, &v, 1e-4, 1e-4, "held");
        }
        sim.up(1);
        for v in sim.hold(0.98, i) {
            assert_same_view(&held, &v, 1e-4, 1e-4, "waiting");
        }
        sim.hold(0.63, i);
        assert_same_view(&sim.view, &settled(i), 1e-9, 1e-9, "returned");
    }
}

#[test]
fn the_view_follows_the_robot_and_keeps_it_in_place_in_the_picture() {
    let place = |v: &camera_rig::CameraView| {
        let robot = v.robot.unwrap();
        let w = frame::to_world(robot.x, robot.y);
        let away = v.position.distance_to(v.target);
        let (ahead, aside) = robot_to_target(v);
        assert!(v.position.distance_to(w) > 0.0);
        (ahead / away, aside / away)
    };
    for mode in DRIVING_MODES {
        let drive = |t: f64| input(mode, pose(5.0 + 2.0 * t, 3.0 + 0.5 * t, 0.4 * t));
        let mut plain = Sim::new(60.0, drive(0.0));
        let mut peeking = Sim::new(60.0, drive(0.0));
        peeking.down(1, 0.0, 0.0);
        peeking.slide(1, -120.0, 0.0);
        let a = plain.run(3.0, drive);
        let b = peeking.run(3.0, drive);
        for (a, b) in a.iter().zip(&b) {
            assert_eq!(a.robot, b.robot);
            let ((ahead, aside), (ahead_home, _)) = (place(b), place(a));
            assert!((ahead - ahead_home).abs() < 1e-9 && aside.abs() < 1e-9);
        }
        let (a, b) = (a.last().unwrap(), b.last().unwrap());
        assert!((turn(a, b).to_degrees() - 41.94).abs() < 0.1, "{mode:?}");

        peeking.rig.peek(PeekInput::Up { finger: finger(1) });
        peeking.rig.peek(PeekInput::Wheel { delta_y: -1e5 });
        let near = peeking.frame(drive(3.0));
        let limit = match mode {
            Mode::Human => 1.778,
            _ => 1.594,
        };
        assert!((near.position.distance_to(near.target) - limit).abs() < 1e-3);
        assert!((place(&near).0 - place(a).0).abs() < 1e-9);
    }
}

fn flipped(i: RigInput) -> RigInput {
    RigInput {
        is_red: i.is_red.map(|is_red| !is_red),
        ..i
    }
}

fn changes_of_driving() -> Vec<(RigInput, RigInput)> {
    let p = pose(8.0, 4.0, 2.5);
    let human = input(Mode::Human, p);
    let mut changes = vec![(human, flipped(human))];
    for from in MODES {
        for to in MODES.into_iter().filter(|to| *to != from) {
            changes.push((input(from, p), input(to, p)));
        }
    }
    changes
}

#[test]
fn a_change_of_driver_leaves_the_view_to_a_held_finger_until_it_lifts() {
    for (from, to) in changes_of_driving() {
        let what = format!("{:?} to {:?}", from.mode, to.mode);
        let mut sim = Sim::new(1000.0, from);
        sim.drag(0.25, -300.0, 60.0, from);
        let mut unchanged = Sim::new(1000.0, from);
        unchanged.rig = sim.rig.clone();
        let mut views = vec![sim.view];
        for n in 0..1500 {
            let x = 200.0 - 0.3 * f64::from(n.min(1000));
            let y = 360.0 + 0.2 * f64::from(n.min(1000));
            sim.slide(1, x, y);
            unchanged.slide(1, x, y);
            if n == 500 {
                sim.down(2, 800.0, 360.0);
                sim.up(2);
                unchanged.down(2, 800.0, 360.0);
                unchanged.up(2);
            }
            let (v, same) = (sim.frame(to), unchanged.frame(from));
            assert_same_view(&v, &same, 1e-9, 1e-9, &what);
            views.push(v);
        }
        let turned = angle_between(&views[0], &views[1000]);
        assert!(
            turned > 1.0,
            "{what}: the finger turned the view {turned} rad"
        );
        assert_smooth(&views, &what);
        if to.mode != Mode::Parked {
            let tint = (sim.view.path.color[0] - settled(to).path.color[0]).abs();
            assert!(tint < 0.02, "{what}: the path shows the new driving");
        }

        sim.up(1);
        let start = angle_between(&sim.view, &settled(to));
        let back = sim.hold(3.0, to);
        views.extend(&back);
        assert_smooth(&views[1400..], &what);
        let left: Vec<f64> = back
            .iter()
            .map(|v| angle_between(v, &settled(to)))
            .collect();
        assert!(
            start - left[0] > 1e-6,
            "{what}: sets off at once, {start} then {}",
            left[0]
        );
        for (ms, w) in left.windows(2).enumerate() {
            assert!(w[1] <= w[0] + 1e-9, "{what}: turns back {ms} ms in");
        }
        assert_same_view(back.last().unwrap(), &settled(to), 1e-3, 1e-3, &what);

        sim.drag(0.25, -100.0, 0.0, to);
        sim.hold(1.0, to);
        let turned = turn(&settled(to), &sim.view).to_degrees();
        assert!((turned - 34.9).abs() < 0.3, "{what}: a new touch, {turned}");
    }
}

/// The largest change of speed between 1 ms frames: of position, and of rotation.
fn worst_kick(views: &[camera_rig::CameraView]) -> (f64, f64) {
    views
        .windows(3)
        .fold((0.0, 0.0), |(position, rotation), w| {
            let residual = |f: fn(&camera_rig::CameraView) -> f64| {
                (f(&w[2]) - 2.0 * f(&w[1]) + f(&w[0])).abs()
            };
            let p = residual(|v| v.position.x)
                .max(residual(|v| v.position.y))
                .max(residual(|v| v.position.z));
            let r = (angle_between(&w[1], &w[2]) - angle_between(&w[0], &w[1])).abs();
            (position.max(p), rotation.max(r))
        })
}

#[test]
fn a_finger_lifted_while_it_moves_after_a_change_of_driver_lets_go_as_smoothly_as_without() {
    for (from, to) in changes_of_driving() {
        let what = format!("{:?} to {:?}", from.mode, to.mode);
        let release = |to: RigInput| {
            let mut sim = Sim::new(1000.0, from);
            sim.drag(0.25, -300.0, 60.0, from);
            sim.hold(0.1, to);
            let mut views = vec![];
            for n in 1..=100 {
                sim.slide(1, 200.0 + 2.0 * f64::from(n), 360.0 - f64::from(n));
                let v = sim.frame(to);
                if n > 60 {
                    views.push(v);
                }
            }
            sim.up(1);
            views.extend(sim.hold(3.0, to));
            assert_same_view(views.last().unwrap(), &settled(to), 1e-3, 1e-3, &what);
            worst_kick(&views)
        };
        let (changed, plain) = (release(to), release(from));
        assert!(
            changed.0 <= plain.0 * 1.01 && changed.1 <= plain.1 * 1.01,
            "{what}: kicks {changed:?} against {plain:?} without the change"
        );
    }
}

#[test]
fn the_last_of_several_changes_of_driver_during_a_drag_is_the_one_shown_on_release() {
    let p = pose(8.0, 4.0, 2.5);
    let [human, ai, parked] = MODES.map(|m| input(m, p));
    for (changes, to) in [
        (vec![ai, parked, ai], ai),
        (vec![parked, ai, human, parked], parked),
        (vec![ai, parked, human], human),
    ] {
        let what = format!("{:?}", changes.iter().map(|i| i.mode).collect::<Vec<_>>());
        let run = |changes: &[RigInput]| {
            let mut sim = Sim::new(1000.0, human);
            sim.drag(0.25, -300.0, 60.0, human);
            for i in changes {
                sim.hold(0.2, *i);
            }
            sim.hold(1.0 - 0.2 * changes.len() as f64, to);
            sim.up(1);
            let mut views = vec![sim.view];
            views.extend(sim.hold(3.0, to));
            views
        };
        let (several, once) = (run(&changes), run(&[]));
        for (a, b) in several.iter().zip(&once) {
            assert_same_view(a, b, 1e-9, 1e-9, &what);
        }
        assert_same_view(several.last().unwrap(), &settled(to), 1e-3, 1e-3, &what);
    }
}

#[test]
fn a_release_after_a_change_of_driver_is_the_same_at_60_and_120_hz() {
    for (from, to) in changes_of_driving() {
        for lift in [40, 120] {
            let what = format!("{:?} to {:?}, lifted at {lift}", from.mode, to.mode);
            let path = |fps: f64| {
                let per_touch = (fps / 60.0).round() as u32;
                let mut sim = Sim::new(fps, from);
                sim.down(1, 0.0, 0.0);
                let mut seen = vec![];
                for n in 1..=(5.0 * fps) as u32 {
                    let touch = n / per_touch;
                    let on_touch = n % per_touch == 0;
                    if on_touch && touch < lift.min(40) {
                        let t = f64::from(touch);
                        sim.slide(1, -9.0 * t, 2.0 * t);
                    } else if on_touch && touch == lift {
                        sim.up(1);
                    }
                    sim.frame(if touch < 20 { from } else { to });
                    if on_touch {
                        seen.push(sim.view);
                    }
                }
                seen
            };
            let (reference, faster) = (path(60.0), path(120.0));
            let mut worst = [0.0f64; 3];
            for (n, (a, b)) in reference.iter().zip(&faster).enumerate() {
                let apart = angle_between(a, b).to_degrees();
                let phase = [40, 100].iter().filter(|k| n >= **k).count();
                worst[phase] = worst[phase].max(apart);
            }
            // Touches reported less often than frames are drawn arrive late on average.
            let most = [1.2, 0.1, 5e-3];
            assert!(
                (0..3).all(|k| worst[k] < most[k]),
                "{what}: {worst:?} deg apart"
            );
            for views in [&reference, &faster] {
                assert_same_view(views.last().unwrap(), &settled(to), 1e-3, 1e-3, &what);
            }
        }
    }
}

#[test]
fn a_takeover_reaches_the_drivers_view_as_fast_with_a_peek_as_without() {
    let p = pose(8.0, 4.0, 2.5);
    let human = input(Mode::Human, p);
    for held_s in [0.0, 0.5] {
        let mut sim = Sim::new(120.0, input(Mode::Ai, p));
        sim.drag(0.25, -300.0, 100.0, input(Mode::Ai, p));
        sim.hold(held_s, human);
        sim.up(1);
        let start = angle_between(&sim.view, &settled(human));
        sim.hold(RigSettings::default().to_human_s * 1.1, human);
        let left = angle_between(&sim.view, &settled(human));
        assert!(
            left < 0.02 * start,
            "held {held_s} s: {left} of {start} rad left"
        );
    }
}

#[test]
fn a_change_of_driver_during_the_return_is_smooth() {
    let p = pose(8.0, 4.0, 0.4);
    for from in MODES {
        for to in MODES.into_iter().filter(|to| *to != from) {
            for into_return in [0.02, 0.1, 0.3, 0.5] {
                let mut sim = Sim::new(1000.0, input(from, p));
                sim.drag(0.1, -120.0, 20.0, input(from, p));
                sim.up(1);
                let mut views = sim.hold(1.0 + into_return, input(from, p));
                views.drain(..1010);
                views.extend(sim.hold(1.5, input(to, p)));
                let change = (into_return * 1000.0) as usize - 10;
                let hitch = |w: &[camera_rig::CameraView]| {
                    (angle_between(&w[1], &w[2]) - angle_between(&w[0], &w[1])).abs()
                };
                let worst = views[change - 5..]
                    .windows(3)
                    .map(hitch)
                    .fold(0.0, f64::max);
                assert!(
                    worst < 0.003,
                    "{from:?} to {to:?} {into_return} s in: {worst} rad"
                );
                sim.hold(1.5, input(to, p));
                assert_same_view(&sim.view, &settled(input(to, p)), 1e-3, 1e-3, "settled");
            }
        }
    }
}

#[test]
fn a_peek_during_a_mode_change_adds_to_it_without_stopping_it() {
    let p = pose(8.0, 4.0, 2.5);
    for from in MODES {
        for to in MODES.into_iter().filter(|to| *to != from) {
            let what = format!("{from:?} to {to:?}");
            let mut sim = Sim::new(1000.0, input(from, p));
            let mut plain = sim.rig.clone();
            let mut views = sim.hold(0.05, input(to, p));
            for _ in 0..50 {
                plain.advance(0.001, &input(to, p));
            }
            sim.down(1, 0.0, 0.0);
            for n in 0..2000 {
                sim.slide(1, -0.4 * f64::from(n.min(250)), 0.1 * f64::from(n.min(250)));
                let v = sim.frame(input(to, p));
                let without = plain.advance(0.001, &input(to, p));
                assert_eq!(v.field_opacity, without.field_opacity, "{what}");
                assert_eq!(v.path, without.path, "{what}");
                assert_eq!(v.robot, without.robot, "{what}");
                views.push(v);
            }
            assert_smooth(&views, &what);
            let turned = turn(&settled(input(to, p)), &sim.view).to_degrees();
            assert!((turned - 34.9).abs() < 0.3, "{what}: {turned}");
            sim.up(1);
            sim.hold(1.7, input(to, p));
            assert_same_view(&sim.view, &settled(input(to, p)), 1e-3, 1e-3, &what);
        }
    }
}

#[test]
fn a_peek_works_the_same_on_a_spinning_robot() {
    let spin = |t: f64| input(Mode::Ai, pose(8.0, 4.0, 10.0 * t));
    let mut plain = Sim::new(120.0, spin(0.0));
    let mut sim = Sim::new(120.0, spin(0.0));
    plain.run(1.0, spin);
    sim.run(1.0, spin);
    sim.down(1, 0.0, 0.0);
    sim.slide(1, -200.0, 0.0);
    let a = plain.run(1.5, |t| spin(1.0 + t));
    let b = sim.run(1.5, |t| spin(1.0 + t));
    let turned = turn(a.last().unwrap(), b.last().unwrap()).to_degrees();
    assert!((turned - 69.9).abs() < 0.2, "{turned}");
    sim.up(1);
    plain.run(1.61, |t| spin(2.5 + t));
    sim.run(1.61, |t| spin(2.5 + t));
    assert_same_view(&plain.view, &sim.view, 1e-9, 1e-9, "returned");
}

#[test]
fn lost_data_neither_ends_a_peek_nor_holds_up_its_return() {
    for mode in MODES {
        let i = input(mode, pose(5.0, 3.0, 0.8));
        let lost = RigInput {
            pose: None,
            pose_trusted: false,
            is_red: None,
            mode: Mode::Unknown,
        };
        let mut sim = Sim::new(60.0, i);
        sim.drag(0.25, -100.0, 0.0, i);
        sim.hold(1.0, lost);
        sim.slide(1, 350.0, 300.0);
        sim.hold(2.0, lost);
        let turned = turn(&settled(i), &sim.view).to_degrees();
        assert!((turned - 52.4).abs() < 0.2, "{mode:?}: {turned}");
        sim.up(1);
        sim.hold(1.61, lost);
        assert_same_view(&sim.view, &settled(i), 1e-9, 1e-9, "returned");
    }
}

#[test]
fn an_odometry_reset_keeps_the_peek() {
    for mode in DRIVING_MODES {
        let mut sim = Sim::new(60.0, input(mode, pose(13.0, 6.0, 1.0)));
        sim.drag(0.25, -100.0, 0.0, input(mode, pose(13.0, 6.0, 1.0)));
        sim.hold(1.0, input(mode, pose(13.0, 6.0, 1.0)));
        let before = sim.view;
        let reset = input(mode, pose(1.5, 2.0, -2.0));
        let after = sim.frame(reset);
        assert!(turn(&before, &after).abs() < 0.05, "{mode:?}");
        sim.hold(4.0, reset);
        let turned = turn(&settled(reset), &sim.view).to_degrees();
        assert!((turned - 34.95).abs() < 0.1, "{mode:?}: {turned}");
    }
}

#[test]
fn a_tap_at_home_changes_nothing() {
    let mut sim = Sim::new(60.0, parked());
    let home = sim.view;
    sim.down(1, 100.0, 100.0);
    sim.frame(parked());
    sim.up(1);
    for v in sim.hold(3.0, parked()) {
        assert_eq!(v, home);
    }
}

#[test]
fn a_view_hidden_after_the_release_is_home_when_it_shows_again() {
    let mut sim = Sim::new(60.0, parked());
    sim.drag(0.25, -300.0, 0.0, parked());
    sim.up(1);
    sim.frame(parked());
    assert_eq!(sim.rig.advance(5.0, &parked()), settled(parked()));
}

#[test]
fn a_drag_after_a_long_gap_is_not_skipped() {
    let mut sim = Sim::new(60.0, parked());
    let home = sim.view;
    sim.down(1, 0.0, 0.0);
    sim.slide(1, -100.0, 0.0);
    sim.up(1);
    sim.view = sim.rig.advance(5.0, &parked());
    assert!(sim.off(&home).0 > 20.0);
}

#[test]
fn closing_a_window_lifts_its_fingers_only() {
    let mut sim = Sim::new(60.0, parked());
    let home = sim.view;
    sim.drag(0.25, -100.0, 0.0, parked());
    sim.rig.release_surface(2);
    sim.hold(3.0, parked());
    assert!((sim.off(&home).0 - 34.95).abs() < 0.1);
    sim.rig.release_surface(1);
    sim.hold(1.61, parked());
    assert_eq!(sim.view, home);
}

#[test]
fn the_camera_never_goes_under_the_carpet_or_into_the_robot_while_driving() {
    let s = RigSettings::default();
    for mode in DRIVING_MODES {
        let i = input(mode, pose(8.0, 4.0, 0.0));
        for dy in [-3000.0, 0.0, 3000.0] {
            let mut sim = Sim::new(60.0, i);
            sim.rig.peek(PeekInput::Wheel { delta_y: -1e5 });
            sim.drag(0.5, 100.0, dy, i);
            let v = sim.hold(1.0, i)[59];
            let robot = v.robot.unwrap();
            let w = frame::to_world(robot.x, robot.y);
            let aside = (v.position.x - w.x).hypot(v.position.z - w.z);
            println!(
                "{mode:?} {dy}: {aside:.2} m aside, {:.2} m up",
                v.position.y
            );
            assert!(v.position.y > s.human.target_height);
            assert!(aside > 0.6 || v.position.y > 1.2);
        }
    }
}

fn polar(v: &camera_rig::CameraView) -> f64 {
    ((v.position.y - v.target.y) / v.position.distance_to(v.target)).acos()
}

/// Towards the floor in the parked view, which rests past that limit, and in
/// the human one, and the top in the human one: the mode, which way the finger
/// goes and the limit's polar angle.
fn edges() -> [(Mode, f64, f64); 3] {
    let s = RigSettings::default();
    [
        (Mode::Parked, -1.0, s.peek_polar[1].max(s.parked.polar)),
        (Mode::Human, -1.0, s.peek_polar[1]),
        (Mode::Human, 1.0, s.peek_polar[0]),
    ]
}

/// Finger 1 goes `px` pixels outwards at 1000 px/s, then stays down; how far
/// past the limit the view is after each 1 ms frame. A view resting at the
/// limit is first turned inwards, so that it reaches the limit at full speed.
fn push(sim: &mut Sim, i: RigInput, dy: f64, limit: f64, px: u32) -> Vec<f64> {
    sim.down(1, 0.0, 0.0);
    let lead = if (polar(&sim.view) - limit).abs() < 1e-6 {
        150
    } else {
        0
    };
    for n in 1..=lead {
        sim.slide(1, 0.0, -dy * f64::from(n));
        sim.frame(i);
    }
    let start = -dy * f64::from(lead);
    (1..=px + lead)
        .map(|n| {
            sim.slide(1, 0.0, start + dy * f64::from(n));
            (polar(&sim.frame(i)) - limit) * -dy
        })
        .collect()
}

#[test]
fn past_a_pitch_limit_the_view_stretches_ever_less_and_only_so_far() {
    let s = RigSettings::default();
    for (mode, dy, limit) in edges() {
        let i = input(mode, pose(8.0, 4.0, 0.6));
        let mut sim = Sim::new(1000.0, i);
        let past = push(&mut sim, i, dy, limit, 3000);
        let first = past.iter().position(|p| *p > 0.0).unwrap();
        let stretched = &past[first..];
        for w in stretched.windows(2) {
            assert!(w[1] >= w[0] - 1e-9, "{mode:?}: {} then {}", w[0], w[1]);
        }
        let gain = |k: usize| stretched[k + 1] - stretched[k];
        for k in [20, 100, 300] {
            assert!(gain(k) > 0.0, "{mode:?}: stopped {k} ms past the limit");
            assert!(
                gain(k * 2) < gain(k),
                "{mode:?}: no more resistance at {k} ms"
            );
        }
        let most = *stretched.last().unwrap();
        println!("{mode:?}: {:.3} deg past the limit", most.to_degrees());
        assert!(most > 0.01 && most < s.peek_stretch, "{mode:?}: {most}");
        assert!(
            most - stretched[stretched.len() / 2] < 0.02 * most,
            "{mode:?}"
        );
        let v = sim.view;
        assert!(v.position.y > v.target.y && polar(&v) > 0.01, "{mode:?}");
    }
}

#[test]
fn a_stretch_springs_back_to_the_limit_soon_after_release_without_passing_it() {
    let s = RigSettings::default();
    for (mode, dy, limit) in edges() {
        let i = input(mode, pose(8.0, 4.0, 0.6));
        let mut sim = Sim::new(1000.0, i);
        let from = *push(&mut sim, i, dy, limit, 500).last().unwrap();
        sim.up(1);
        let past: Vec<f64> = sim
            .hold(0.99, i)
            .iter()
            .map(|v| (polar(v) - limit) * -dy)
            .collect();
        assert!(from - past[0] < 1e-3 * from, "{mode:?}: sets off from rest");
        for w in past.windows(2) {
            assert!(w[1] <= w[0] + 1e-12, "{mode:?}: {} then {}", w[0], w[1]);
        }
        let settle = (s.peek_settle_s * 1000.0).round() as usize - 1;
        assert!(past[settle / 3] < 0.5 * from, "{mode:?}: slow");
        for (ms, p) in past.iter().enumerate() {
            assert!(*p > -1e-9, "{mode:?}: past the limit at {ms} ms");
            if ms >= settle {
                assert!(p.abs() < 1e-9, "{mode:?}: {p} at {ms} ms");
            }
        }
        sim.hold(0.62, i);
        assert_same_view(&sim.view, &settled(i), 1e-9, 1e-9, "home");
    }
}

#[test]
fn turning_back_past_a_limit_moves_the_view_back_on_the_next_frame() {
    for fps in [60.0, 120.0] {
        for (mode, dy, limit) in edges() {
            let i = input(mode, pose(8.0, 4.0, 0.6));
            let mut sim = Sim::new(fps, i);
            sim.drag(0.2, 0.0, 400.0 * dy, i);
            let before = (polar(&sim.view) - limit) * -dy;
            assert!(before > 0.0, "{mode:?} at {fps} fps: not stretched");
            sim.slide(1, 500.0, 300.0 + 390.0 * dy);
            let after = (polar(&sim.frame(i)) - limit) * -dy;
            assert!(
                after < before - 1e-5,
                "{mode:?} at {fps} fps: {before} then {after}"
            );
        }
    }
}

#[test]
fn the_return_sets_off_from_rest_and_takes_as_long_as_before() {
    let home = settled(parked());
    let mut sim = Sim::new(120.0, parked());
    sim.drag(0.25, -300.0, 0.0, parked());
    sim.up(1);
    sim.hold(1.0, parked());
    let from = sim.off(&home).0;
    let mut yaws = vec![from];
    for _ in 0..72 {
        sim.frame(parked());
        yaws.push(sim.off(&home).0);
    }
    let steps: Vec<f64> = yaws.windows(2).map(|w| (w[0] - w[1]).abs()).collect();
    let fastest = steps.iter().copied().fold(0.0, f64::max);
    assert!(steps[0] < 0.03 * fastest, "{} against {fastest}", steps[0]);
    assert!(steps[0] < 1e-3 * from, "{} of {from}", steps[0]);
    assert!(steps[steps.len() - 1] < 0.03 * fastest);
    assert_eq!(sim.view, home);
}

#[test]
fn a_stretch_and_its_return_are_the_same_at_any_frame_rate() {
    let i = parked();
    let home = settled(i);
    let path = |fps: f64| {
        let mut sim = Sim::new(fps, i);
        let per_touch = (fps / 60.0).round() as u32;
        let mut seen = vec![];
        sim.down(1, 0.0, 0.0);
        let mut at = [0.0, 0.0];
        for n in 0..(3.0 * fps) as u32 {
            if n % per_touch == 0 {
                let touch = n / per_touch;
                let step = match touch {
                    0..18 => [-6.0, -8.0],
                    18..21 => [-3.0, 1.0],
                    21..24 => [-2.0, -2.0],
                    _ => [0.0, 0.0],
                };
                at = [at[0] + step[0], at[1] + step[1]];
                if touch == 30 {
                    sim.up(1);
                } else if touch < 30 {
                    sim.slide(1, at[0], at[1]);
                }
            }
            sim.frame(i);
            if (n + 1) % per_touch == 0 {
                let (yaw, pitch, _) = sim.off(&home);
                seen.push([yaw, pitch]);
            }
        }
        seen
    };
    let reference = path(60.0);
    for fps in [120.0, 240.0] {
        for (n, (a, b)) in reference.iter().zip(path(fps)).enumerate() {
            // Touches reported less often than frames are drawn arrive late on
            // average, which shows most while the finger moves.
            let [yaw, pitch] = match n {
                0..6 => [1.2, 0.5],
                6..30 => [1.2, 0.1],
                30..90 => [0.2, 0.015],
                _ => [0.002, 1e-6],
            };
            assert!(
                (a[0] - b[0]).abs() < yaw && (a[1] - b[1]).abs() < pitch,
                "{a:?} at 60 fps, {b:?} at {fps}, {n} frames in"
            );
        }
        assert!(reference[29][1] > 3.0, "stretched when let go");
    }
}
