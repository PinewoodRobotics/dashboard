//! Other robots whose tracks stand in one another. Needs a GPU, and no models.
#![cfg(any(target_os = "macos", windows))]

mod common;

use std::time::Duration;

use common::{FakeHost, Image};
use protocol::{
    Bumpers, DriveMode, DriveState, FieldPose, OtherRobot, ROBOTS_VERSION, Robots, Scene,
    ToProducer,
};

const TIMEOUT: Duration = Duration::from_secs(20);

fn robot(id: u8, bumpers: Bumpers, position: [f64; 2], confidence: f32) -> OtherRobot {
    OtherRobot {
        id,
        bumpers,
        position,
        velocity: None,
        heading: None,
        sigma_m: 0.1,
        confidence: Some(confidence),
        coasting: false,
        contact: None,
    }
}

fn rendered(robots: &[OtherRobot]) -> Image {
    let flags = ["--max-ahead", "1", "--step-hz", "60"].map(String::from);
    let mut host = FakeHost::launch(env!("CARGO_BIN_EXE_comp-renderer"), &flags);
    host.send(&ToProducer::Drive(DriveState {
        mode: DriveMode::Human,
        is_red: Some(false),
        pose: Some(FieldPose {
            x: 6.4,
            y: 4.0,
            heading: 0.0,
        }),
        pose_trusted: true,
    }));
    host.send(&ToProducer::Robots(Robots {
        version: ROBOTS_VERSION,
        at_us: protocol::now_us(),
        extrapolate_s: 0.3,
        opacity: 1.0,
        robots: robots.to_vec(),
    }));
    host.open(1, Scene::HeadsUp, (1280, 720), 1000);
    let ring = host.ring(1, TIMEOUT);
    let slot = (0..150)
        .map(|_| host.frame(1, ring.generation, TIMEOUT).slot)
        .last();
    ring.read(slot.unwrap())
}

fn is_blue([r, _, b, _]: [u8; 4], at_least: u8, over_red: u8) -> bool {
    b >= at_least && b >= r.saturating_add(over_red)
}

/// The pixels as blue as `rim`, which the sides are not, with `blue` alone stay blue with a sure red
/// robot at each place.
fn assert_whole(blue: OtherRobot, rim: (u8, u8), places: &[[f64; 2]]) {
    let alone = rendered(&[blue]);
    let seen: Vec<_> = (0..alone.height)
        .flat_map(|y| (0..alone.width).map(move |x| (x, y)))
        .filter(|&(x, y)| is_blue(alone.pixel(x, y), rim.0, rim.1))
        .collect();
    assert!(seen.len() > 500, "{} pixels", seen.len());
    for &place in places {
        let both = rendered(&[robot(1, Bumpers::Red, place, 1.0), blue]);
        let is_gone = |&&(x, y): &&(u32, u32)| !is_blue(both.pixel(x, y), 110, 0);
        let gone = seen.iter().filter(is_gone).count();
        assert!(
            gone * 100 < seen.len() * 3,
            "{gone} of {} pixels are gone with the other at {place:?}",
            seen.len()
        );
    }
}

#[test]
fn a_robot_that_stands_in_another_shows_the_whole_top_of_its_bumper() {
    assert_whole(
        robot(2, Bumpers::Blue, [8.4, 4.0], 1.0),
        (190, 80),
        &[[8.6, 4.1], [8.2, 3.9], [8.4, 4.3], [8.45, 3.75]],
    );
}

#[test]
fn an_unsure_robot_shows_its_whole_outline_over_a_solid_one() {
    assert_whole(
        robot(2, Bumpers::Blue, [8.4, 4.0], 0.3),
        (150, 60),
        &[[8.5, 4.0], [8.6, 4.05], [8.2, 3.9]],
    );
}
