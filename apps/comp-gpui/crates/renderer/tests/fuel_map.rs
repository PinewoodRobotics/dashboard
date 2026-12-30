//! Where on the field the ball map puts its glow. Needs a GPU, and no models.
#![cfg(any(target_os = "macos", windows))]

mod common;

use std::time::Duration;

use common::{FakeHost, Image};
use dash_core::dash::wire::{FUEL_CELL_M, FUEL_CELLS, FUEL_COLS};
use protocol::{
    Bumpers, DriveMode, DriveState, FieldPose, OtherRobot, ROBOTS_VERSION, Robots, Scene,
    ToProducer,
};

const TIMEOUT: Duration = Duration::from_secs(20);
const COL: usize = 39;
const ROW: usize = 11;

fn rendered(message: &ToProducer) -> Image {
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
    host.send(message);
    host.open(1, Scene::HeadsUp, (1280, 720), 1000);
    let ring = host.ring(1, TIMEOUT);
    let slot = (0..150)
        .map(|_| host.frame(1, ring.generation, TIMEOUT).slot)
        .last();
    ring.read(slot.unwrap())
}

/// The left, top, right and bottom of the pixels that are `wanted`.
fn bounds(image: &Image, wanted: impl Fn([u8; 4]) -> bool) -> [u32; 4] {
    let mut seen = 0;
    let mut bounds = [u32::MAX, u32::MAX, 0, 0];
    for y in 0..image.height {
        for x in 0..image.width {
            if wanted(image.pixel(x, y)) {
                let [left, top, right, bottom] = bounds;
                bounds = [left.min(x), top.min(y), right.max(x), bottom.max(y)];
                seen += 1;
            }
        }
    }
    assert!(seen > 200, "{seen} pixels");
    bounds
}

#[test]
fn the_balls_of_a_cell_glow_where_a_robot_in_that_cell_stands() {
    let mut balls_20th = vec![0; FUEL_CELLS];
    balls_20th[ROW * FUEL_COLS + COL] = 255;
    let glow = rendered(&ToProducer::Fuel { balls_20th });
    let robot = rendered(&ToProducer::Robots(Robots {
        version: ROBOTS_VERSION,
        at_us: protocol::now_us(),
        extrapolate_s: 0.3,
        opacity: 1.0,
        robots: vec![OtherRobot {
            id: 1,
            bumpers: Bumpers::Blue,
            position: [COL, ROW].map(|cell| (cell as f64 + 0.5) * FUEL_CELL_M),
            velocity: None,
            heading: None,
            sigma_m: 0.1,
            confidence: Some(1.0),
            coasting: false,
            contact: None,
        }],
    }));

    let glow = bounds(&glow, |[r, g, b, _]| r > 90 && g > 70 && b < r / 2);
    let robot = bounds(&robot, |[r, _, b, _]| b > 110 && b > r.saturating_add(60));
    let [x, y] = [0, 1].map(|axis| glow[axis].midpoint(glow[axis + 2]));
    assert!(
        (robot[0]..=robot[2]).contains(&x) && (robot[1]..=robot[3]).contains(&y),
        "the glow {glow:?} is not centered on the robot {robot:?}"
    );
}
