//! Drives comp-renderer without a window: saves a frame as a PNG and measures frame rates with
//! every frame acked at once.
//!
//! cargo run --release -p renderer --example fake_host -- robot|minimap|cube WxH FPS SECONDS OUT.png
//!     [renderer flags such as --robot PATH --field PATH]

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    use std::time::{Duration, Instant};

    use protocol::Scene;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let [scene, size, fps, seconds, out, flags @ ..] = args.as_slice() else {
        panic!("usage: fake_host robot|minimap|cube WxH FPS SECONDS OUT.png [renderer flags]");
    };
    let scene = match scene.as_str() {
        "robot" => Scene::Robot,
        "minimap" => Scene::Minimap,
        _ => Scene::Cube,
    };
    let (width, height) = size.split_once('x').expect("size as WxH");
    let renderer = std::env::current_exe()
        .unwrap()
        .with_file_name("../comp-renderer");
    let launched = Instant::now();
    let mut host = common::FakeHost::launch(renderer.to_str().unwrap(), flags);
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

    let first_image = common::read_slot(ring.ids[first.slot as usize]);

    let start = Instant::now();
    let mut gpu_ms = Vec::new();
    let mut last = first;
    while start.elapsed().as_secs_f32() < seconds.parse().unwrap() {
        last = host.frame(1, ring.generation, Duration::from_secs(5));
        gpu_ms.push(last.gpu_ms);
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
    let image = common::read_slot(ring.ids[last.slot as usize]);
    if scene == Scene::Robot {
        let same = image.rgba == first_image.rgba;
        println!("first and last frame identical: {same}");
    }
    let file = std::fs::File::create(out).unwrap();
    let mut encoder = png::Encoder::new(file, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&image.rgba)
        .unwrap();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
