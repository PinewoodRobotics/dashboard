//! Drives comp-renderer without a window: saves a frame as a PNG and measures frame rates with
//! every frame acked at once.
//!
//! cargo run --release -p renderer --example fake_host -- robot|minimap|heads-up|cube WxH FPS SECONDS OUT.png
//!     [--compare] [renderer flags such as --robot PATH --field PATH]
//!
//! --compare reads every frame back and saves the ones that differ from the first, which a camera
//! and robot at rest (robot, cube) never should. It costs frame rate.

#[cfg(any(target_os = "macos", windows))]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(any(target_os = "macos", windows))]
fn main() {
    use std::time::{Duration, Instant};

    use protocol::Scene;

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let compare = args.iter().any(|arg| arg == "--compare");
    args.retain(|arg| arg != "--compare");
    let [scene, size, fps, seconds, out, flags @ ..] = args.as_slice() else {
        panic!(
            "usage: fake_host robot|minimap|heads-up|cube WxH FPS SECONDS OUT.png [--compare] \
             [renderer flags]"
        );
    };
    let out = std::path::Path::new(out);
    let scene = match scene.as_str() {
        "robot" => Scene::Robot,
        "minimap" => Scene::Minimap,
        "heads-up" => Scene::HeadsUp,
        _ => Scene::Cube,
    };
    let (width, height) = size.split_once('x').expect("size as WxH");
    let exe = format!("comp-renderer{}", std::env::consts::EXE_SUFFIX);
    let here = std::env::current_exe().unwrap();
    let renderer = here
        .ancestors()
        .skip(1)
        .take(2)
        .map(|folder| folder.join(&exe))
        .find(|path| path.exists())
        .expect("comp-renderer is neither beside this program nor one folder up");
    let launched = Instant::now();
    let mut host = common::FakeHost::launch(renderer.to_str().unwrap(), flags);
    if scene == Scene::HeadsUp {
        for message in drive_sim::DriveSim::new(false).messages(None, 5.0) {
            host.send(&message);
        }
    }
    host.open(
        1,
        scene,
        (width.parse().unwrap(), height.parse().unwrap()),
        fps.parse().unwrap(),
    );
    let ring = host.ring(1, Duration::from_secs(30));
    let first = host.frame(1, ring.generation, Duration::from_secs(60));
    println!(
        "first frame {} ms after launch",
        launched.elapsed().as_millis()
    );

    let first_image = ring.read(first.slot);

    let start = Instant::now();
    let mut gpu_ms = Vec::new();
    let mut last = first;
    let mut differing = 0;
    while start.elapsed().as_secs_f32() < seconds.parse().unwrap() {
        last = host.frame(1, ring.generation, Duration::from_secs(5));
        gpu_ms.push(last.gpu_ms);
        if compare {
            let image = ring.read(last.slot);
            if image.rgba != first_image.rgba {
                differing += 1;
                println!(
                    "frame {} differs, at {:.1} s",
                    last.seq,
                    start.elapsed().as_secs_f32()
                );
                if differing <= 20 {
                    image.save(&out.with_extension(format!("{}.png", last.seq)));
                }
            }
        }
    }
    if !gpu_ms.is_empty() {
        gpu_ms.sort_by(f32::total_cmp);
        println!(
            "{:.1} fps, gpu ms median {:.2}, p95 {:.2}",
            gpu_ms.len() as f32 / start.elapsed().as_secs_f32(),
            gpu_ms[gpu_ms.len() / 2],
            gpu_ms[gpu_ms.len() * 95 / 100]
        );
    }
    if compare {
        println!("{differing} of {} frames differ", gpu_ms.len());
    }
    let image = ring.read(last.slot);
    if scene == Scene::Robot {
        let same = image.rgba == first_image.rgba;
        println!("first and last frame identical: {same}");
    }
    image.save(out);
}

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {}
