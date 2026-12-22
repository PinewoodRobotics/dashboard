//! Renders the simulated run of `drive-sim` through comp-renderer, frame by frame at a fixed time
//! step, into an H.264 video and stills, or only times it.
//!
//! cargo run --release -p renderer --example render_run -- OUT_DIR
//!     [--size 1920x1080] [--fps 60] [--red] [--from S] [--to S] [--stills S,S,..] [--no-video]
//!     [--timing] [--renderer PATH] [--robots: five other robots from drive-sim's tracker]
//!     [--peek: with scripted fingers on the view, drawn as dots]
//!     [renderer flags such as --robot PATH --field PATH]

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    run::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod run {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use drive_sim::{DURATION_S, DriveSim, touches};
    use protocol::{Pointer, PointerKind, Scene, ToProducer, buttons};

    use super::common::{FakeHost, Image};

    pub fn main() {
        let mut args = std::env::args().skip(1);
        let out = PathBuf::from(args.next().expect("usage: render_run OUT_DIR [options]"));
        let (mut size, mut fps) = ("1920x1080".to_string(), 60u32);
        let (mut from, mut to) = (0.0, DURATION_S);
        let (mut red, mut video, mut peek, mut robots) = (false, true, false, false);
        let mut stills: Vec<f64> = Vec::new();
        let mut flags = Vec::new();
        let mut timing = false;
        let mut renderer = std::env::current_exe()
            .unwrap()
            .with_file_name("../comp-renderer");
        while let Some(arg) = args.next() {
            let mut value = || args.next().expect("a value after the option");
            match arg.as_str() {
                "--size" => size = value(),
                "--fps" => fps = value().parse().unwrap(),
                "--from" => from = value().parse().unwrap(),
                "--to" => to = value().parse().unwrap(),
                "--stills" => stills = value().split(',').map(|s| s.parse().unwrap()).collect(),
                "--red" => red = true,
                "--peek" => peek = true,
                "--robots" => robots = true,
                "--no-video" => video = false,
                "--timing" => (timing, video) = (true, false),
                "--renderer" => renderer = value().into(),
                _ => flags.push(arg),
            }
        }
        let (width, height) = size.split_once('x').expect("size as WxH");
        let size = (width.parse().unwrap(), height.parse().unwrap());
        // Slots are reused only after an ack, and the scene moves one step per frame, so every
        // frame shows exactly the state sent before the ack that let it start.
        flags.extend(["--max-ahead", "1", "--step-hz"].map(String::from));
        flags.push(fps.to_string());

        std::fs::create_dir_all(&out).unwrap();
        let name = if red { "run-red" } else { "run-blue" };
        let mut encoder = video.then(|| encoder(&out.join(format!("{name}.mp4")), size, fps));
        let (mut gpu_ms, mut cpu_ms) = (Vec::new(), Vec::new());
        let sim = DriveSim::new(red);
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        for message in sim.messages(None, from) {
            host.send(&message);
        }
        if let Some(value) = sim.robots(None, from).filter(|_| robots) {
            host.send(&ToProducer::Robots(value));
        }
        host.open(1, Scene::HeadsUp, size, 1000);
        let ring = host.ring(1, Duration::from_secs(30));
        let count = ((to - from) * f64::from(fps)).round() as u32;
        for index in 0..count {
            let t = from + f64::from(index) / f64::from(fps);
            let frame = host.unacked_frame(1, ring.generation, Duration::from_secs(60));
            gpu_ms.push(frame.gpu_ms);
            cpu_ms.push(frame.cpu_ms);
            let mut image = (!timing).then(|| ring.read(frame.slot));
            if let Some(image) = image.as_mut().filter(|_| peek) {
                for finger in touches::fingers(t) {
                    draw_finger(image, finger);
                }
            }
            if let (Some(encoder), Some(image)) = (&mut encoder, &image) {
                let pipe = encoder.stdin.as_mut().unwrap();
                pipe.write_all(&image.rgba).unwrap();
            }
            if let Some(image) = &image
                && stills
                    .iter()
                    .any(|still| (still - t).abs() < 0.5 / f64::from(fps))
            {
                image.save(&out.join(format!("{name}-{t:05.2}.png")));
            }
            let next = t + 1.0 / f64::from(fps);
            for message in sim.messages(Some(t), next) {
                host.send(&message);
            }
            if let Some(value) = sim.robots(Some(t), next).filter(|_| robots) {
                host.send(&ToProducer::Robots(value));
            }
            for touch in touches::touches(t, next).into_iter().filter(|_| peek) {
                host.send(&ToProducer::Pointer(Pointer {
                    view: 1,
                    kind: PointerKind::Touch,
                    id: touch.id,
                    phase: touch.phase,
                    x: touch.x,
                    y: touch.y,
                    button: buttons::NONE,
                    mods: 0,
                    wheel_x: 0.0,
                    wheel_y: 0.0,
                    magnify: 1.0,
                    stamp: protocol::now_us(),
                }));
            }
            host.send(&ToProducer::Ack {
                view: 1,
                generation: ring.generation,
                slot: frame.slot,
                seq: frame.seq,
                painted: None,
            });
        }
        drop(host);
        if let Some(mut encoder) = encoder {
            drop(encoder.stdin.take());
            assert!(encoder.wait().unwrap().success(), "ffmpeg failed");
        }
        println!("{count} frames in {}", out.display());
        for (name, mut ms) in [("gpu", gpu_ms), ("main thread cpu", cpu_ms)] {
            ms.sort_by(f32::total_cmp);
            let at = |share: f32| ms[((ms.len() - 1) as f32 * share) as usize];
            println!(
                "{name} ms: p10 {:.2}, median {:.2}, p95 {:.2}, max {:.2}",
                at(0.1),
                at(0.5),
                at(0.95),
                at(1.0)
            );
        }
    }

    fn draw_finger(image: &mut Image, [x, y]: [f32; 2]) {
        let scale = image.width as f32 / touches::VIEW[0];
        let (x, y, radius) = (x * scale, y * scale, 18.0 * scale);
        for (index, pixel) in image.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let index = index as u32;
            let (px, py) = (index % image.width, index / image.width);
            let distance = (px as f32 - x).hypot(py as f32 - y);
            let share = 0.55 * (radius - distance).clamp(0.0, 1.0);
            for value in &mut pixel[..3] {
                *value += ((255.0 - f32::from(*value)) * share) as u8;
            }
        }
    }

    fn encoder(path: &std::path::Path, (width, height): (u32, u32), fps: u32) -> Child {
        Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
            ])
            .args(["-s", &format!("{width}x{height}"), "-r", &fps.to_string()])
            .args([
                "-i", "-", "-c:v", "libx264", "-preset", "medium", "-crf", "18",
            ])
            .args([
                "-vf",
                "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
            ])
            .args(["-colorspace", "bt709", "-color_primaries", "bt709"])
            .args(["-color_trc", "bt709", "-movflags", "+faststart"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .expect("ffmpeg")
    }
}
