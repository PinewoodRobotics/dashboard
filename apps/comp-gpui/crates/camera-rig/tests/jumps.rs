mod common;

use std::f64::consts::PI;

use camera_rig::{CameraView, Mode, RigInput, RigSettings, RobotPose};
use common::*;
use dash_core::field::wrap;

const FPS: f64 = 120.0;
const HALF_TURN: f64 = PI + 0.05;

fn headings() -> impl Iterator<Item = f64> {
    (-17..=18).map(|n| f64::from(n) * 10f64.to_radians())
}

fn offset(p: RobotPose, meters: f64, turn: f64) -> RobotPose {
    pose(
        p.x + meters * 0.6,
        p.y + meters * 0.8,
        wrap(p.heading + turn, -PI, PI),
    )
}

/// A pose stream sampled at 50 Hz like the robot's, driving along a curve.
fn driving(t: f64) -> RobotPose {
    let t = (t * 50.0).floor() / 50.0;
    pose(5.0 + 2.0 * t, 3.0 + 0.5 * (t * 1.5).sin(), 0.4 + 0.9 * t)
}

#[track_caller]
fn assert_settles(sim: &mut Sim, at: RigInput, what: &str) {
    sim.hold(3.0, at);
    assert_same_view(&sim.view, &settled(at), 1e-3, 1e-3, what);
}

#[test]
fn an_auto_preview_ending_away_from_the_robot_cuts_it_there_and_turns_once() {
    for meters in [0.0, 0.2, 0.66, 1.4] {
        for turn in headings() {
            let end = driving(3.0);
            let real = offset(end, meters, turn);
            let mut sim = Sim::new(FPS, input(Mode::Ai, driving(0.0)));
            sim.run(3.0, |t| input(Mode::Ai, driving(t)));
            let mut views = vec![sim.view];
            views.extend(sim.hold(2.5, input(Mode::Parked, real)));
            let what = format!("{meters} m, {:.0} deg", turn.to_degrees());
            if meters > 0.3 || turn.abs() > 0.53 {
                let drawn = views[1].robot.unwrap();
                let off = (drawn.x - real.x).hypot(drawn.y - real.y);
                let turned = wrap(drawn.heading - real.heading, -PI, PI).abs();
                assert!(off < 0.15 && turned < 0.1, "{what}: robot cuts to its pose");
            }
            let travel = seen_travel(&views);
            assert!(travel < HALF_TURN, "{what}: camera turns {travel} rad");
            assert_settles(&mut sim, input(Mode::Parked, real), &what);
        }
    }
}

#[test]
fn an_auto_preview_starting_near_the_robot_turns_once() {
    for meters in [0.2, 0.66, 1.4] {
        for turn in headings() {
            let real = pose(2.0, 2.0, 0.55);
            let start = offset(real, meters, turn);
            let auto = |t: f64| pose(start.x + 0.8 * t, start.y, start.heading + 0.3 * t);
            let mut sim = Sim::new(FPS, input(Mode::Parked, real));
            sim.hold(1.0, input(Mode::Parked, real));
            let mut views = vec![sim.view];
            views.extend(sim.run(2.5, |t| input(Mode::Ai, auto(t))));
            let what = format!("{meters} m, {:.0} deg", turn.to_degrees());
            let travel = seen_travel(&views);
            assert!(travel < HALF_TURN, "{what}: camera turns {travel} rad");
        }
    }
}

/// The reset lands `lag_frames` after the mode changes, before it if negative.
fn reset_near_a_mode_change(
    from: Mode,
    to: Mode,
    old: RobotPose,
    new: RobotPose,
    lag_frames: i32,
) -> (Vec<CameraView>, usize, Sim) {
    let mut sim = Sim::new(FPS, input(from, old));
    sim.hold(2.0, input(from, old));
    let mut views = vec![sim.view];
    let mut reset_at = 0;
    for n in -12..240 {
        let mode = if n < 0 { from } else { to };
        let p = if n < lag_frames { old } else { new };
        if n == lag_frames {
            reset_at = views.len() - 1;
        }
        views.push(sim.frame(input(mode, p)));
    }
    (views, reset_at, sim)
}

#[test]
fn an_odometry_reset_near_a_mode_change_turns_the_camera_the_short_way() {
    let changes = [
        (Mode::Parked, Mode::Ai),
        (Mode::Parked, Mode::Human),
        (Mode::Ai, Mode::Parked),
        (Mode::Human, Mode::Parked),
        (Mode::Ai, Mode::Human),
        (Mode::Human, Mode::Ai),
    ];
    let mut worst = (0.0, String::new());
    for (from, to) in changes {
        for meters in [0.1, 1.0] {
            for degrees in [
                -170.0, -90.0, -45.0, -25.0, 10.0, 20.0, 28.0, 45.0, 90.0, 170.0,
            ] {
                for lag_frames in [-12, -7, -4, -2, -1, 0, 1, 2, 5] {
                    let old = pose(2.0, 2.0, 0.55);
                    let new = offset(old, meters, f64::to_radians(degrees));
                    let (views, reset_at, mut sim) =
                        reset_near_a_mode_change(from, to, old, new, lag_frames);
                    let what = format!(
                        "{from:?} to {to:?}, {meters} m {degrees} deg, {lag_frames} frames late"
                    );
                    let counted = if lag_frames > 0 {
                        &views[reset_at..]
                    } else {
                        &views[..]
                    };
                    let travel = seen_travel(counted);
                    if travel > worst.0 {
                        worst = (travel, what.clone());
                    }
                    assert!(travel < HALF_TURN, "{what}: camera turns {travel} rad");
                    assert_settles(&mut sim, input(to, new), &what);
                }
            }
        }
    }
    println!("most turned: {worst:?}");
}

#[test]
fn a_teleport_leaves_no_speed_behind() {
    for (from, to) in [(Mode::Ai, Mode::Parked), (Mode::Parked, Mode::Ai)] {
        for turn in headings() {
            let old = pose(6.0, 3.0, 1.0);
            let new = offset(old, 0.6, turn);
            let mut sim = Sim::new(1000.0, input(from, old));
            sim.hold(1.0, input(from, old));
            let mut views = vec![sim.view];
            views.extend(sim.hold(3.0, input(to, new)));
            let what = format!("{from:?} to {to:?} at {:.0} deg", turn.to_degrees());
            assert_smooth(&views[1..], &what);
            let fastest = views
                .windows(2)
                .map(|w| seen_turn(&w[0], &w[1]) * 1000.0)
                .fold(0.0, f64::max);
            assert!(fastest < 7.0, "{what}: turns {fastest} rad/s");
        }
    }
}

#[test]
fn a_robot_back_in_contact_nearby_glides_there_in_place_in_the_picture() {
    for mode in [Mode::Human, Mode::Ai] {
        for meters in [0.3, 0.8, 1.4] {
            for degrees in [0.0, 60.0, -150.0] {
                let p = pose(5.0, 3.0, 0.8);
                let back = offset(p, meters, f64::to_radians(degrees));
                let lost = RigInput {
                    pose_trusted: false,
                    ..input(mode, p)
                };
                let mut sim = Sim::new(1000.0, input(mode, p));
                let before = robot_to_target(&sim.view);
                let mut views = sim.hold(2.0, lost);
                views.extend(sim.hold(1.0, input(mode, back)));
                let what = format!("{mode:?} back {meters} m {degrees} deg");
                assert_smooth(&views, &what);
                for w in views.windows(2) {
                    let (a, b) = (robot_to_target(&w[0]), robot_to_target(&w[1]));
                    let moved = (a.0 - b.0).hypot(a.1 - b.1);
                    assert!(moved < 1e-3, "{what}: robot moves {moved} m in the picture");
                    let spun = wrap(
                        w[1].robot.unwrap().heading - w[0].robot.unwrap().heading,
                        -PI,
                        PI,
                    );
                    assert!(
                        spun.abs() < 0.02,
                        "{what}: robot spins {spun} rad in a frame"
                    );
                }
                let after = robot_to_target(&sim.view);
                assert!(
                    (after.0 - before.0).abs() < 1e-3 && after.1.abs() < 1e-6,
                    "{what}"
                );
                assert!(seen_travel(&views) < HALF_TURN, "{what}");
                assert_settles(&mut sim, input(mode, back), &what);
                assert_eq!(
                    sim.view
                        .robot
                        .map(|r| (r.x, r.y))
                        .map(|(x, y)| ((x - back.x).abs() < 1e-6, (y - back.y).abs() < 1e-6)),
                    Some((true, true))
                );
            }
        }
    }
}

#[test]
fn a_robot_back_in_contact_far_away_cuts_there_without_turning_the_view() {
    for mode in [Mode::Human, Mode::Ai] {
        let p = pose(5.0, 3.0, 0.8);
        let back = pose(9.0, 5.0, -2.5);
        let lost = RigInput {
            pose: None,
            ..input(mode, p)
        };
        let mut sim = Sim::new(60.0, input(mode, p));
        sim.hold(2.0, lost);
        let before = sim.view;
        let after = sim.frame(input(mode, back));
        assert_eq!(after.robot, Some(back), "{mode:?}");
        assert!(turn(&before, &after).abs() < 0.05, "{mode:?}: no snap turn");
        let (ahead, aside) = robot_to_target(&after);
        let wanted = match mode {
            Mode::Ai => RigSettings::default().ai.look_ahead,
            _ => RigSettings::default().human.look_ahead,
        };
        assert!(
            (ahead - wanted).abs() < 1e-6 && aside.abs() < 1e-6,
            "{mode:?}"
        );
        let mut views = vec![after];
        views.extend(sim.hold(3.0, input(mode, back)));
        assert!(seen_travel(&views) < HALF_TURN, "{mode:?}");
        assert_settles(&mut sim, input(mode, back), &format!("{mode:?}"));
    }
}
