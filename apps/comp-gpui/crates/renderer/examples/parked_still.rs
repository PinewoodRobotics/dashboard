//! Draws the picture that stands in for the parked heads-up view until its first frame:
//!
//! cargo run --release -p renderer --example parked_still -- crates/app/assets/field/parked.png
//!     --robot PATH --field PATH

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    use std::time::Duration;

    use protocol::{DriveMode, DriveState, Scene, ToProducer};

    const SIZE: (u32, u32) = (2400, 1080);
    const TIMEOUT: Duration = Duration::from_secs(60);

    let mut args = std::env::args().skip(1);
    let out = args.next().expect("usage: parked_still OUT.png [options]");
    let renderer = std::env::current_exe()
        .unwrap()
        .with_file_name("../comp-renderer");
    let mut host = common::FakeHost::launch(renderer.to_str().unwrap(), &args.collect::<Vec<_>>());
    host.send(&ToProducer::Drive(DriveState {
        mode: DriveMode::Parked,
        ..DriveState::UNKNOWN
    }));
    host.open(1, Scene::HeadsUp, SIZE, 60);
    let ring = host.ring(1, TIMEOUT);
    let frame = host.frame(1, ring.generation, TIMEOUT);
    ring.read(frame.slot).save(out.as_ref());
}

#[cfg(not(target_os = "macos"))]
fn main() {}
