mod common;

use std::f64::consts::PI;

use camera_rig::{CameraView, Mode, RigInput, RigSettings, RobotPose};
use common::*;
use dash_core::field::wrap;

const FPS: f64 = 120.0;
const HANDOVERS: [(Mode, Mode); 2] = [(Mode::Ai, Mode::Human), (Mode::Human, Mode::Ai)];

fn side(is_red: bool, mode: Mode, p: RobotPose) -> RigInput {
    RigInput {
        is_red: Some(is_red),
        ..input(mode, p)
    }
}

fn ai_share(v: &CameraView) -> f64 {
    (v.path.color[0] - HUMAN_GRAY[0]) / (AI_BLUE[0] - HUMAN_GRAY[0])
}

#[test]
fn a_handover_between_a_person_and_an_ai_is_one_eased_turn_the_short_way() {
    for is_red in [false, true] {
        for n in -17..=17 {
            let p = pose(8.0, 4.0, f64::from(n) * 10f64.to_radians());
            for (from, to) in HANDOVERS {
                let end = settled(side(is_red, to, p));
                let mut sim = Sim::new(FPS, side(is_red, from, p));
                let start = sim.view;
                let shortest = turn(&start, &end);
                let mut views = vec![start];
                views.extend(sim.hold(3.0, side(is_red, to, p)));
                let what = format!("red={is_red} {from:?} to {to:?} at {n}0 deg");

                let turns: Vec<f64> = views.windows(2).map(|w| turn(&w[0], &w[1])).collect();
                let swept: f64 = turns.iter().map(|t| t.abs()).sum();
                let backwards: f64 = turns
                    .iter()
                    .map(|t| (-t * shortest.signum()).max(0.0))
                    .sum();
                assert!(shortest.abs() <= PI + 1e-9, "{what}");
                assert!(
                    (swept - shortest.abs()).abs() < 0.01,
                    "{what}: swept {swept}"
                );
                let either_way = shortest.abs() > PI - 1e-3;
                assert!(
                    either_way || backwards < 1e-3,
                    "{what}: turns back {backwards} rad"
                );

                if shortest.abs() < 20f64.to_radians() {
                    continue;
                }
                let fastest = turns.iter().fold(0.0f64, |a, t| a.max(t.abs()));
                let peak_s = turns.iter().position(|t| t.abs() == fastest).unwrap() as f64 / FPS;
                assert!(fastest * FPS < 7.0, "{what}: {} rad/s", fastest * FPS);
                assert!(
                    turns[0].abs() < 0.2 * fastest,
                    "{what}: starts at {}",
                    turns[0]
                );
                assert!(
                    (0.1..0.3).contains(&peak_s),
                    "{what}: fastest at {peak_s} s"
                );
                let left = |v: &CameraView| turn(v, &end).abs() / shortest.abs();
                let done_s = views.iter().rposition(|v| left(v) > 0.02).unwrap() as f64 / FPS;
                assert!((0.8..=1.2).contains(&done_s), "{what}: done in {done_s} s");
                assert!(turns[turns.len() - 1].abs() < 1e-6, "{what}: still turning");
            }
        }
    }
}

#[test]
fn the_path_changes_color_in_step_with_the_handover_turn() {
    for heading in [0.4, 2.0, -2.9] {
        let p = pose(8.0, 4.0, heading);
        for (from, to) in HANDOVERS {
            let end = settled(input(to, p));
            let mut sim = Sim::new(FPS, input(from, p));
            let whole = turn(&sim.view, &end);
            let (was, will) = (ai_share(&sim.view), ai_share(&end));
            for v in sim.hold(2.0, input(to, p)) {
                let turned = 1.0 - turn(&v, &end) / whole;
                let tinted = (ai_share(&v) - was) / (will - was);
                assert!(
                    (turned - tinted).abs() < 0.02,
                    "{from:?} to {to:?} at {heading}: turned {turned}, tinted {tinted}"
                );
            }
        }
    }
}

/// The driver takes over while the robot still turns or spins, as at the
/// end of an auto or in a replay. The camera keeps the speed it had, so it
/// may carry on for a moment before it turns the short way.
#[test]
fn taking_over_from_a_turning_or_spinning_ai_turns_the_short_way() {
    let mut most = 0.0f64;
    for rate in [-6.0, -2.5, -1.5, 0.8, 2.5, 6.0] {
        for n in -8..=8 {
            let start = f64::from(n) * 22.5f64.to_radians();
            let turning =
                |mode, t: f64| input(mode, pose(8.0, 4.0, wrap(start + rate * t, -PI, PI)));
            let mut sim = Sim::new(FPS, turning(Mode::Ai, 0.0));
            sim.run(2.0, |t| turning(Mode::Ai, t));
            let at = sim.view;
            let end = settled(turning(Mode::Human, 0.0));
            let shortest = turn(&at, &end).abs();
            let mut views = vec![at];
            views.extend(sim.run(3.0, |t| turning(Mode::Human, 2.0 + t)));
            let what = format!("{rate} rad/s from {:.0} deg", start.to_degrees());
            let swept: f64 = views.windows(2).map(|w| turn(&w[0], &w[1]).abs()).sum();
            most = most.max(swept - shortest);
            assert!(
                swept < shortest + 5.5f64.to_radians(),
                "{what}: swept {swept} of {shortest}"
            );
            assert!(shortest <= PI + 1e-9, "{what}");
            let fastest = views
                .windows(2)
                .map(|w| turn(&w[0], &w[1]).abs() * FPS)
                .fold(0.0, f64::max);
            assert!(fastest < 7.0, "{what}: {fastest} rad/s");
            assert_same_view(&sim.view, &end, 1e-3, 1e-3, &what);
        }
    }
    println!(
        "most carried past the short way: {:.2} deg",
        most.to_degrees()
    );
}

fn preview(t: f64) -> RobotPose {
    pose(3.0 + 1.2 * t, 2.0 + 0.3 * t, 0.2 + 0.4 * t)
}

#[test]
fn an_auto_preview_ending_away_from_the_robot_fades_it_out_as_it_was_and_in_where_it_is() {
    let s = RigSettings::default();
    for (meters, degrees) in [(0.0, 120.0), (0.7, -60.0), (1.4, 175.0), (0.4, 15.0)] {
        let end = preview(3.0);
        let real = pose(
            end.x + meters,
            end.y - meters * 0.5,
            wrap(end.heading + f64::to_radians(degrees), -PI, PI),
        );
        let mut sim = Sim::new(FPS, input(Mode::Ai, preview(0.0)));
        sim.run(3.0, |t| input(Mode::Ai, preview(t)));
        let before = sim.view;
        let mut views = vec![before];
        views.extend(sim.hold(2.0, input(Mode::Parked, real)));
        let what = format!("{meters} m {degrees} deg");

        let shown = |v: &CameraView| v.robot_shown.unwrap();
        let first = shown(&views[1]);
        let aside = |v: &CameraView, r: RobotPose| wrap(camera_heading(v) - r.heading, -PI, PI);
        assert!(
            (aside(&views[1], first.pose) - aside(&before, shown(&before).pose)).abs() < 0.02,
            "{what}: still turned as it was in the picture"
        );
        assert!(first.opacity > 0.9, "{what}: {}", first.opacity);

        let opacities: Vec<f64> = views[1..].iter().map(|v| shown(v).opacity).collect();
        let faintest = opacities.iter().copied().fold(1.0, f64::min);
        let gone = opacities.iter().position(|o| *o == faintest).unwrap();
        let back = gone + opacities[gone..].iter().position(|o| *o == 1.0).unwrap();
        assert!(faintest < 0.02, "{what}: {faintest}");
        assert!(
            (gone as f64 / FPS - s.robot_fade_out_s).abs() < 2.0 / FPS,
            "{what}: gone after {gone} frames"
        );
        assert!(
            (back as f64 / FPS - s.robot_fade_out_s - s.robot_fade_in_s).abs() < 2.0 / FPS,
            "{what}: back after {back} frames"
        );
        for (n, w) in opacities.windows(2).enumerate() {
            assert!(
                (w[1] - w[0]).abs() < 1.6 / (FPS * s.robot_fade_out_s),
                "{what}: pops at {n}"
            );
            let rising = n + 1 > gone;
            assert!(
                rising == (w[1] >= w[0]),
                "{what}: fades out once and in once, frame {n}"
            );
        }
        for v in &views[1..] {
            let r = shown(v);
            let at_real = (r.pose.heading - v.robot.unwrap().heading).abs() < 1e-9;
            assert!(
                at_real || r.opacity > 0.0,
                "{what}: moves only while unseen"
            );
            if r.opacity > 0.0 && !at_real {
                assert_eq!(r.pose.heading, first.pose.heading, "{what}");
            }
        }
        assert_eq!(shown(&sim.view).pose, sim.view.robot.unwrap(), "{what}");
    }
}

#[test]
fn a_robot_is_never_faded_where_it_cuts_unseen_while_driving_or_in_a_spin() {
    let real = pose(5.0, 4.0, -2.0);
    let mut sim = Sim::new(FPS, input(Mode::Parked, real));
    sim.hold(1.0, input(Mode::Parked, real));
    let mut views = sim.run(2.0, |t| input(Mode::Ai, preview(t)));
    views.extend(sim.hold(1.0, input(Mode::Ai, pose(9.0, 2.0, 1.0))));
    views.extend(sim.hold(1.0, input(Mode::Human, pose(9.0, 2.0, 1.0))));
    views.extend(sim.hold(1.0, input(Mode::Human, pose(6.0, 6.0, -1.0))));
    let spin = |mode, t: f64| {
        let t = (t * 25.0).floor() / 25.0;
        input(mode, pose(6.0, 6.0, wrap(-1.0 + 8.0 * t, -PI, PI)))
    };
    let change_s = 1.0 - 1.0 / FPS;
    views.extend(sim.run(change_s, |t| spin(Mode::Ai, t)));
    views.extend(sim.run(1.0, |t| spin(Mode::Human, change_s + t)));
    for (n, v) in views.iter().enumerate() {
        let r = v.robot_shown.unwrap();
        assert_eq!(r.opacity, 1.0, "frame {n}");
        assert_eq!(r.pose, v.robot.unwrap(), "frame {n}");
    }
}
