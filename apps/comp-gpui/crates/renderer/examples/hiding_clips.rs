//! Renders clips of the robot going out of sight behind the field, frame by frame at a fixed time
//! step: past the back of the hub, near the hub as a finger turns the camera around it, under the
//! trench, and up to the driver station wall. Prints how long the frames took, and with
//! `--no-video` also from one to the next, as fast as they come.
//!
//! cargo run --release -p renderer --example hiding_clips -- OUT_DIR [--size 1920x1080]
//!     [--only hub,pan,trench,wall] [--stills S,S,..] [--no-video] [--renderer PATH]
//!     [--fuel: a map of made-up balls] [renderer flags such as --robot PATH --field PATH]

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use common::FakeHost;
    use drive_sim::DriveSim;
    use drive_sim::fuel::Fuel;
    use protocol::{
        DriveMode, DriveState, FieldPose, Pointer, PointerKind, PointerPhase, Scene, ToProducer,
        buttons,
    };

    const FPS: f64 = 60.0;
    const LEAD_IN: usize = 60;
    const TURN_PX: f64 = 1030.0;

    struct Clip {
        name: &'static str,
        mode: DriveMode,
        is_red: bool,
        seconds: f64,
        pose: fn(f64) -> [f64; 3],
        /// How far a finger has turned the camera, in turns.
        turned: Option<fn(f64) -> f64>,
    }
    fn ease(from: f64, to: f64, share: f64) -> f64 {
        let t = share.clamp(0.0, 1.0);
        from + (to - from) * t * t * (3.0 - 2.0 * t)
    }
    let clips = [
        Clip {
            name: "hub",
            mode: DriveMode::Human,
            is_red: false,
            seconds: 8.0,
            pose: |t| {
                let y = ease(1.9, 6.2, t / 3.6) + ease(0.0, -4.3, (t - 4.2) / 3.6);
                [5.95, y, 0.35 * (t * 0.8).sin()]
            },
            turned: None,
        },
        Clip {
            name: "pan",
            mode: DriveMode::Ai,
            is_red: false,
            seconds: 10.0,
            pose: |_| [5.85, 4.5, 0.3],
            turned: Some(|t| {
                let around = ease(0.0, 1.13, t / 6.0);
                around + 0.025 * (4.0 * (t - 6.0).max(0.0)).sin()
            }),
        },
        Clip {
            name: "trench",
            mode: DriveMode::Ai,
            is_red: false,
            seconds: 6.0,
            pose: |t| [ease(2.2, 7.4, t / 6.0), 0.66, 0.0],
            turned: None,
        },
        Clip {
            name: "wall",
            mode: DriveMode::Human,
            is_red: true,
            seconds: 6.0,
            pose: |t| {
                let x = ease(12.9, 16.0, t / 2.6) - ease(0.0, 3.1, (t - 3.4) / 2.6);
                [x, 4.2, 0.6]
            },
            turned: None,
        },
    ];

    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("usage: hiding_clips OUT_DIR [options]"));
    let mut size = "1920x1080".to_string();
    let (mut only, mut video, mut stills) = (None, true, Vec::<f64>::new());
    let mut renderer = std::env::current_exe()
        .unwrap()
        .with_file_name("../comp-renderer");
    let mut flags: Vec<String> = ["--max-ahead", "1", "--step-hz", "60"]
        .map(String::from)
        .to_vec();
    let mut fuel = None;
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value after the option");
        match arg.as_str() {
            "--size" => size = value(),
            "--only" => only = Some(value()),
            "--stills" => stills = value().split(',').map(|s| s.parse().unwrap()).collect(),
            "--no-video" => video = false,
            "--fuel" => fuel = Some(Fuel::new(&DriveSim::new(false))),
            "--renderer" => renderer = value().into(),
            _ => flags.push(arg),
        }
    }
    let (width, height) = size.split_once('x').expect("size as WxH");
    std::fs::create_dir_all(&out).unwrap();

    for clip in clips {
        if only
            .as_ref()
            .is_some_and(|only: &String| !only.split(',').any(|name| name == clip.name))
        {
            continue;
        }
        let mut encoder = video.then(|| {
            Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-f", "rawvideo"])
                .args(["-pix_fmt", "rgba", "-s", &size, "-r", "60", "-i", "-"])
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-vf"])
                .arg("scale=out_color_matrix=bt709:out_range=tv,format=yuv420p")
                .args(["-colorspace", "bt709", "-color_primaries", "bt709"])
                .args(["-color_trc", "bt709", "-movflags", "+faststart"])
                .arg(out.join(format!("{}.mp4", clip.name)))
                .stdin(Stdio::piped())
                .spawn()
                .expect("ffmpeg")
        });
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        let drive = |t: f64| {
            let [x, y, heading] = (clip.pose)(t);
            ToProducer::Drive(DriveState {
                mode: clip.mode,
                is_red: Some(clip.is_red),
                pose: Some(FieldPose { x, y, heading }),
                pose_trusted: true,
            })
        };
        let finger = |phase, turned: f64| {
            ToProducer::Pointer(Pointer {
                view: 1,
                kind: PointerKind::Touch,
                id: 1,
                phase,
                x: (20.0 + TURN_PX * turned) as f32,
                y: 270.0,
                button: buttons::NONE,
                mods: 0,
                wheel_x: 0.0,
                wheel_y: 0.0,
                magnify: 1.0,
                stamp: protocol::now_us(),
            })
        };
        host.send(&drive(0.0));
        if let Some(balls) = fuel.as_ref().and_then(|fuel| fuel.balls_20th(None, 7.0)) {
            host.send(&ToProducer::Fuel {
                balls_20th: balls.to_vec(),
            });
        }
        let size = (width.parse().unwrap(), height.parse().unwrap());
        host.open(1, Scene::HeadsUp, size, 1000);
        let ring = host.ring(1, Duration::from_secs(30));
        let frames = (clip.seconds * FPS) as usize;
        let (mut gpu_ms, mut cpu_ms, mut apart_ms) = (Vec::new(), Vec::new(), Vec::new());
        let mut before = Instant::now();
        for index in 0..LEAD_IN + frames {
            let frame = host.frame(1, ring.generation, Duration::from_secs(60));
            let now = Instant::now();
            let apart = now - std::mem::replace(&mut before, now);
            if index >= LEAD_IN {
                apart_ms.push(apart.as_secs_f32() * 1000.0);
                let t = (index - LEAD_IN) as f64 / FPS;
                gpu_ms.push(frame.gpu_ms);
                cpu_ms.push(frame.cpu_ms);
                let is_still = stills.iter().any(|still| (still - t).abs() < 0.5 / FPS);
                if encoder.is_some() || is_still {
                    let image = ring.read(frame.slot);
                    if let Some(encoder) = &mut encoder {
                        let pipe = encoder.stdin.as_mut().unwrap();
                        pipe.write_all(&image.rgba).unwrap();
                    }
                    if is_still {
                        image.save(&out.join(format!("{}-{t:05.2}.png", clip.name)));
                    }
                }
                host.send(&drive(t + 1.0 / FPS));
                if let Some(turned) = clip.turned {
                    host.send(&finger(PointerPhase::Move, turned(t + 1.0 / FPS)));
                }
            } else if index == LEAD_IN - 1 && clip.turned.is_some() {
                host.send(&finger(PointerPhase::Down, 0.0));
            }
        }
        drop(host);
        if let Some(mut encoder) = encoder {
            drop(encoder.stdin.take());
            assert!(encoder.wait().unwrap().success(), "ffmpeg failed");
        }
        let mut times = vec![("gpu", gpu_ms), ("main thread", cpu_ms)];
        if !video {
            times.push(("apart", apart_ms));
        }
        for (name, mut ms) in times {
            ms.sort_by(f32::total_cmp);
            let [median, late, most] =
                [0.5, 0.95, 1.0].map(|share| ms[((ms.len() - 1) as f32 * share) as usize]);
            println!(
                "{}: {name} median {median:.2} ms, p95 {late:.2} ms, max {most:.2} ms",
                clip.name
            );
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {}
