//! Renders the simulated run of `drive-sim` through comp-renderer, frame by frame at a fixed time
//! step, into an H.264 video and stills.
//!
//! cargo run --release -p renderer --example render_run -- OUT_DIR
//!     [--size 1920x1080] [--fps 60] [--red] [--from S] [--to S] [--stills S,S,..] [--no-video]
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

    use drive_sim::{DURATION_S, DriveSim};
    use protocol::{Scene, ToProducer};

    use super::common::{FakeHost, read_slot};

    pub fn main() {
        let mut args = std::env::args().skip(1);
        let out = PathBuf::from(args.next().expect("usage: render_run OUT_DIR [options]"));
        let (mut size, mut fps) = ("1920x1080".to_string(), 60u32);
        let (mut from, mut to) = (0.0, DURATION_S);
        let (mut red, mut video) = (false, true);
        let mut stills: Vec<f64> = Vec::new();
        let mut flags = Vec::new();
        while let Some(arg) = args.next() {
            let mut value = || args.next().expect("a value after the option");
            match arg.as_str() {
                "--size" => size = value(),
                "--fps" => fps = value().parse().unwrap(),
                "--from" => from = value().parse().unwrap(),
                "--to" => to = value().parse().unwrap(),
                "--stills" => stills = value().split(',').map(|s| s.parse().unwrap()).collect(),
                "--red" => red = true,
                "--no-video" => video = false,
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
        let renderer = std::env::current_exe()
            .unwrap()
            .with_file_name("../comp-renderer");
        let sim = DriveSim::new(red);
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        for message in sim.messages(None, from) {
            host.send(&message);
        }
        host.open(1, Scene::HeadsUp, size, 1000);
        let ring = host.ring(1, Duration::from_secs(30));
        let count = ((to - from) * f64::from(fps)).round() as u32;
        for index in 0..count {
            let t = from + f64::from(index) / f64::from(fps);
            let frame = host.unacked_frame(1, ring.generation, Duration::from_secs(60));
            let image = read_slot(ring.ids[frame.slot as usize]);
            if let Some(encoder) = &mut encoder {
                let pipe = encoder.stdin.as_mut().unwrap();
                pipe.write_all(&image.rgba).unwrap();
            }
            if stills
                .iter()
                .any(|still| (still - t).abs() < 0.5 / f64::from(fps))
            {
                image.save(&out.join(format!("{name}-{t:05.2}.png")));
            }
            let next = t + 1.0 / f64::from(fps);
            for message in sim.messages(Some(t), next) {
                host.send(&message);
            }
            host.send(&ToProducer::Ack {
                view: 1,
                generation: ring.generation,
                slot: frame.slot,
                seq: frame.seq,
            });
        }
        drop(host);
        if let Some(mut encoder) = encoder {
            drop(encoder.stdin.take());
            assert!(encoder.wait().unwrap().success(), "ffmpeg failed");
        }
        println!("{count} frames in {}", out.display());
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
