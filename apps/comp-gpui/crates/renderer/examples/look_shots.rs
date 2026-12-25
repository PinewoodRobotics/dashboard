//! Renders the heads-up view at a fixed list of shots, for comparing looks: a person driving
//! mid-field, FSD following its path, the parked close-up, the robot under a trench, a high view
//! of the whole field and other robots close by. The parked close-up is there three times,
//! mid-field, where a match starts and on a bump, and has to look the same but for the side its
//! light comes from. Red and blue other robots, sure and unsure of, stand in the driving shots.
//! The sight shots put structures beyond, over and before the robot: the red robot in front of its
//! hub with a path past it and with a path that has just ended, the robot under a trench and just
//! out of it, the robot just past the hub, a little farther, where the hub half clears for it, and
//! farther past it, and just past the hub with the camera zoomed all the way out, where the hub
//! hides it, and the robot close to its driver station wall, which hides the front of it. The robots
//! shots put other robots near, far and one behind another, the touch shots have pairs of them that
//! stand in one another, both sure, one unsure and both unsure, and the rail and gate shots have a
//! guardrail close by. Prints the median GPU and main thread time of each shot's last frames.
//! `--orbit` turns the camera around the robot in 36 steps with a finger instead, into
//! `OUT_DIR/NAME-orbit/00.png` and on, after a turn of the wheel by `--wheel` and a drag down by
//! `--tilt` pixels. `--moving` drives the robot back and forth along its heading, for the times.
//!
//! cargo run --release -p renderer --example look_shots -- OUT_DIR [--size 1920x1080]
//!     [--only human,fsd,parked,parked-start,parked-bump,trench,wide,others,hub-path,hub-ended,
//!     trench-under,trench-out,near-hub,mid-hub,past-hub,hub-hides,wall,robots-near,robots-far,
//!     robots-overlap,touch-solid,touch-mixed,touch-unsure,rail,gate]
//!     [--orbit [--wheel DELTA] [--tilt PX]] [--moving] [--renderer PATH]
//!     [renderer flags such as --robot PATH]

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    use std::f64::consts::PI;
    use std::path::PathBuf;
    use std::time::Duration;

    use protocol::{
        Bumpers, DriveMode, DriveState, FieldPose, OtherRobot, Pointer, PointerKind, PointerPhase,
        ROBOTS_VERSION, Robots, Scene, ToProducer, buttons,
    };

    use common::FakeHost;

    struct Shot {
        name: &'static str,
        mode: DriveMode,
        pose: [f64; 3],
        through: &'static [[f64; 2]],
        wide: bool,
        red: bool,
        /// The path is taken away after this many frames.
        path_ends_at: Option<usize>,
        /// Zooms the camera all the way out, and holds a finger down so that it stays there.
        zoom_out: bool,
        /// Alliance, place, heading and confidence.
        others: &'static [(Bumpers, [f64; 2], Option<f64>, f32)],
    }
    let shots = [
        Shot {
            name: "human",
            mode: DriveMode::Human,
            pose: [6.4, 3.3, 0.5],
            through: &[
                [6.4, 3.3],
                [7.5, 3.75],
                [8.8, 3.7],
                [10.0, 2.8],
                [11.2, 2.0],
            ],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [8.6, 2.5], Some(2.8), 1.0),
                (Bumpers::Blue, [9.6, 4.7], Some(-2.2), 1.0),
                (Bumpers::Red, [10.6, 3.3], None, 0.3),
                (Bumpers::Blue, [7.9, 5.1], Some(-1.0), 0.3),
            ],
        },
        Shot {
            name: "fsd",
            mode: DriveMode::Ai,
            pose: [7.1, 1.9, 0.12],
            through: &[
                [7.1, 1.9],
                [8.5, 2.12],
                [9.8, 2.9],
                [10.45, 4.2],
                [10.1, 5.6],
                [8.8, 6.4],
            ],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [9.1, 1.2], Some(2.6), 1.0),
                (Bumpers::Blue, [8.6, 3.6], Some(-0.4), 1.0),
                (Bumpers::Blue, [10.9, 1.9], None, 0.3),
                (Bumpers::Red, [9.9, 4.3], Some(3.6), 0.3),
            ],
        },
        Shot {
            name: "parked",
            mode: DriveMode::Parked,
            pose: [6.4, 3.3, 0.5],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "parked-start",
            mode: DriveMode::Parked,
            pose: [14.141, 1.3, PI],
            through: &[],
            wide: false,
            red: true,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "parked-bump",
            mode: DriveMode::Parked,
            pose: [4.2, 2.6, 0.5],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "trench",
            mode: DriveMode::Ai,
            pose: [4.35, 0.66, 0.0],
            through: &[[4.35, 0.66], [5.4, 0.66], [6.4, 0.8], [7.4, 1.3]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "wide",
            mode: DriveMode::Human,
            pose: [8.27, 5.6, 0.0],
            through: &[],
            wide: true,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "others",
            mode: DriveMode::Human,
            pose: [6.4, 3.3, 0.5],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [7.9, 3.1], Some(2.4), 1.0),
                (Bumpers::Blue, [8.3, 4.6], Some(-2.0), 1.0),
                (Bumpers::Red, [9.3, 3.4], None, 0.3),
                (Bumpers::Blue, [9.5, 5.1], Some(-1.2), 0.3),
            ],
        },
        Shot {
            name: "hub-path",
            mode: DriveMode::Ai,
            pose: [12.95, 4.035, PI],
            through: &[[12.95, 4.035], [12.0, 5.0], [11.0, 5.4], [9.8, 5.0]],
            wide: false,
            red: true,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "hub-ended",
            mode: DriveMode::Ai,
            pose: [12.95, 4.035, PI],
            through: &[[12.95, 4.035], [11.9, 4.035], [10.8, 4.035]],
            wide: false,
            red: true,
            path_ends_at: Some(60),
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "trench-under",
            mode: DriveMode::Ai,
            pose: [4.62, 0.66, 0.0],
            through: &[[4.62, 0.66], [5.6, 0.66], [6.6, 0.8], [7.6, 1.3]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "trench-out",
            mode: DriveMode::Ai,
            pose: [5.75, 0.66, 0.0],
            through: &[[5.75, 0.66], [6.7, 0.7], [7.7, 1.1], [8.6, 1.8]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "near-hub",
            mode: DriveMode::Ai,
            pose: [5.75, 4.035, 0.0],
            through: &[[5.75, 4.035], [6.8, 4.035], [7.8, 4.4], [8.8, 5.0]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "mid-hub",
            mode: DriveMode::Ai,
            pose: [6.44, 4.035, 0.0],
            through: &[[6.44, 4.035], [7.5, 4.035], [8.5, 4.4], [9.5, 5.0]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "past-hub",
            mode: DriveMode::Ai,
            pose: [6.9, 4.035, 0.0],
            through: &[[6.9, 4.035], [7.9, 4.035], [8.9, 4.4], [9.9, 5.0]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "hub-hides",
            mode: DriveMode::Ai,
            pose: [5.75, 4.035, 0.0],
            through: &[[5.75, 4.035], [6.8, 4.035], [7.8, 4.4], [8.8, 5.0]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: true,
            others: &[],
        },
        Shot {
            name: "wall",
            mode: DriveMode::Human,
            pose: [14.426, 4.235, 0.601],
            through: &[],
            wide: false,
            red: true,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "robots-near",
            mode: DriveMode::Ai,
            pose: [6.4, 3.3, 0.2],
            through: &[[6.4, 3.3], [7.6, 3.5], [9.0, 3.6], [10.6, 3.2]],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [7.7, 4.6], Some(-0.6), 1.0),
                (Bumpers::Blue, [7.9, 2.4], Some(0.9), 1.0),
                (Bumpers::Red, [9.2, 2.3], Some(2.6), 0.3),
                (Bumpers::Blue, [9.2, 4.9], Some(-2.2), 0.3),
            ],
        },
        Shot {
            name: "robots-far",
            mode: DriveMode::Human,
            pose: [6.2, 4.0, 0.0],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [10.0, 4.9], Some(2.8), 1.0),
                (Bumpers::Blue, [10.0, 3.2], Some(-2.8), 1.0),
                (Bumpers::Red, [10.2, 2.0], Some(3.0), 0.3),
                (Bumpers::Blue, [10.2, 6.1], None, 0.3),
            ],
        },
        Shot {
            name: "robots-overlap",
            mode: DriveMode::Human,
            pose: [6.4, 4.0, 0.0],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [8.1, 4.85], Some(0.0), 0.3),
                (Bumpers::Blue, [9.1, 4.9], Some(0.0), 1.0),
                (Bumpers::Blue, [8.1, 3.15], None, 0.1),
                (Bumpers::Red, [9.1, 3.1], Some(3.1), 0.3),
            ],
        },
        Shot {
            name: "touch-solid",
            mode: DriveMode::Human,
            pose: [6.4, 4.0, 0.0],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [8.0, 4.9], None, 1.0),
                (Bumpers::Red, [8.25, 4.8], None, 0.7),
                (Bumpers::Red, [8.0, 3.2], Some(0.4), 1.0),
                (Bumpers::Blue, [8.3, 3.0], Some(-0.3), 1.0),
                (Bumpers::Blue, [9.4, 4.1], Some(2.6), 0.6),
                (Bumpers::Red, [9.45, 4.25], Some(2.9), 0.8),
            ],
        },
        Shot {
            name: "touch-mixed",
            mode: DriveMode::Human,
            pose: [6.4, 4.0, 0.0],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [8.0, 4.9], Some(0.2), 1.0),
                (Bumpers::Red, [8.2, 4.75], Some(0.5), 0.3),
                (Bumpers::Blue, [8.0, 3.2], None, 0.3),
                (Bumpers::Red, [8.3, 3.0], Some(-0.3), 0.9),
                (Bumpers::Blue, [9.4, 4.1], Some(2.6), 1.0),
                (Bumpers::Red, [9.45, 4.25], None, 0.1),
            ],
        },
        Shot {
            name: "touch-unsure",
            mode: DriveMode::Human,
            pose: [6.4, 4.0, 0.0],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[
                (Bumpers::Red, [8.0, 4.9], Some(0.2), 0.3),
                (Bumpers::Red, [8.2, 4.75], Some(0.5), 0.4),
                (Bumpers::Blue, [8.0, 3.2], None, 0.3),
                (Bumpers::Red, [8.3, 3.0], Some(-0.3), 0.4),
                (Bumpers::Blue, [9.4, 4.1], Some(2.6), 0.1),
                (Bumpers::Red, [9.45, 4.25], None, 0.4),
            ],
        },
        Shot {
            name: "rail",
            mode: DriveMode::Human,
            pose: [7.4, 1.0, -0.35],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
        Shot {
            name: "gate",
            mode: DriveMode::Human,
            pose: [12.8, 1.1, -0.35],
            through: &[],
            wide: false,
            red: false,
            path_ends_at: None,
            zoom_out: false,
            others: &[],
        },
    ];

    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("usage: look_shots OUT_DIR [options]"));
    let mut size = "1920x1080".to_string();
    let mut only: Option<String> = None;
    let mut orbit = false;
    let mut moving = false;
    let mut renderer = std::env::current_exe()
        .unwrap()
        .with_file_name("../comp-renderer");
    let (mut wheel, mut tilt) = (0.0, 0.0);
    let mut flags: Vec<String> = ["--max-ahead", "1", "--step-hz", "60"]
        .map(String::from)
        .to_vec();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--size" => size = args.next().expect("a size"),
            "--only" => only = args.next(),
            "--orbit" => orbit = true,
            "--moving" => moving = true,
            "--renderer" => renderer = args.next().expect("a path").into(),
            "--wheel" => wheel = args.next().expect("a delta").parse().unwrap(),
            "--tilt" => tilt = args.next().expect("pixels").parse().unwrap(),
            _ => flags.push(arg),
        }
    }
    let (width, height) = size.split_once('x').expect("size as WxH");
    let size = (width.parse().unwrap(), height.parse().unwrap());
    std::fs::create_dir_all(&out).unwrap();

    let pointer = |phase, x: f32, y: f32, wheel_y: f32| {
        ToProducer::Pointer(Pointer {
            view: 1,
            kind: PointerKind::Touch,
            id: 1,
            phase,
            x,
            y,
            button: buttons::NONE,
            mods: 0,
            wheel_x: 0.0,
            wheel_y,
            magnify: 1.0,
            stamp: protocol::now_us(),
        })
    };
    for shot in shots {
        if only
            .as_ref()
            .is_some_and(|only| !only.split(',').any(|name| name == shot.name))
        {
            continue;
        }
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        if !shot.through.is_empty() {
            host.send(&ToProducer::PlannedPath {
                points: curve(shot.through),
                rolling: false,
            });
        }
        let [x, y, heading] = shot.pose;
        let drive = |ahead: f64| {
            ToProducer::Drive(DriveState {
                mode: shot.mode,
                is_red: Some(shot.red),
                pose: Some(FieldPose {
                    x: x + ahead * heading.cos(),
                    y: y + ahead * heading.sin(),
                    heading,
                }),
                pose_trusted: true,
            })
        };
        host.send(&drive(0.0));
        if !shot.others.is_empty() {
            let robots = shot.others.iter().zip(1..).map(
                |(&(bumpers, position, heading, confidence), id)| OtherRobot {
                    id,
                    bumpers,
                    position,
                    velocity: None,
                    heading,
                    sigma_m: 0.1,
                    confidence: Some(confidence),
                    coasting: false,
                    contact: None,
                },
            );
            host.send(&ToProducer::Robots(Robots {
                version: ROBOTS_VERSION,
                at_us: protocol::now_us(),
                extrapolate_s: 0.3,
                opacity: 1.0,
                robots: robots.collect(),
            }));
        }
        host.open(1, Scene::HeadsUp, size, 1000);
        let ring = host.ring(1, Duration::from_secs(30));
        if orbit {
            const STEPS: usize = 36;
            const TURN_PX: f32 = 1030.0;
            let dir = out.join(format!("{}-orbit", shot.name));
            std::fs::create_dir_all(&dir).unwrap();
            for index in 0..90 {
                host_frame(&mut host, ring.generation);
                if shot.path_ends_at == Some(index) {
                    host.send(&ToProducer::PlannedPath {
                        points: Vec::new(),
                        rolling: false,
                    });
                }
            }
            let start = 20.0;
            let wheel = if shot.zoom_out { 4000.0 } else { wheel };
            if wheel != 0.0 {
                host.send(&pointer(PointerPhase::Wheel, start, 270.0, wheel));
                host_frame(&mut host, ring.generation);
            }
            host.send(&pointer(PointerPhase::Down, start, 270.0, 0.0));
            let turned = 270.0 + tilt;
            host.send(&pointer(PointerPhase::Move, start, turned, 0.0));
            for step in 0..STEPS {
                for sub in 1..=4 {
                    let x = start + TURN_PX * (step as f32 + sub as f32 / 4.0 - 1.0) / STEPS as f32;
                    if step > 0 {
                        host.send(&pointer(PointerPhase::Move, x, turned, 0.0));
                    }
                    host_frame(&mut host, ring.generation);
                }
                let mut slot = 0;
                for _ in 0..20 {
                    slot = host_frame(&mut host, ring.generation);
                }
                ring.read(slot).save(&dir.join(format!("{step:02}.png")));
            }
            continue;
        }
        let mut slot = 0;
        let (mut gpu_ms, mut cpu_ms) = (Vec::new(), Vec::new());
        for index in 0..150 {
            if moving {
                host.send(&drive(0.3 * (index as f64 / 15.0).sin()));
            }
            let frame = host.frame(1, ring.generation, Duration::from_secs(60));
            slot = frame.slot;
            if index >= 90 {
                gpu_ms.push(frame.gpu_ms);
                cpu_ms.push(frame.cpu_ms);
            }
            if shot.path_ends_at == Some(index) {
                host.send(&ToProducer::PlannedPath {
                    points: Vec::new(),
                    rolling: false,
                });
            }
            if shot.zoom_out {
                match index {
                    60 => host.send(&pointer(PointerPhase::Wheel, 480.0, 270.0, 4000.0)),
                    61 => host.send(&pointer(PointerPhase::Down, 480.0, 270.0, 0.0)),
                    _ => {}
                }
            }
            if !shot.wide {
                continue;
            }
            match index {
                40 => host.send(&pointer(PointerPhase::Wheel, 480.0, 270.0, 4000.0)),
                45 => host.send(&pointer(PointerPhase::Down, 480.0, 200.0, 0.0)),
                46..=75 => {
                    let step = (index - 45) as f32;
                    host.send(&pointer(
                        PointerPhase::Move,
                        480.0 + 8.6 * step,
                        200.0 + 3.0 * step,
                        0.0,
                    ));
                }
                _ => {}
            }
        }
        ring.read(slot)
            .save(&out.join(format!("{}.png", shot.name)));
        let median = |mut ms: Vec<f32>| {
            ms.sort_by(f32::total_cmp);
            ms[ms.len() / 2]
        };
        println!(
            "{}: gpu {:.2} ms, main thread {:.2} ms",
            shot.name,
            median(gpu_ms),
            median(cpu_ms)
        );
    }
}

#[cfg(target_os = "macos")]
fn host_frame(host: &mut common::FakeHost, generation: u32) -> u32 {
    host.frame(1, generation, std::time::Duration::from_secs(60))
        .slot
}

#[cfg(target_os = "macos")]
fn curve(through: &[[f64; 2]]) -> Vec<[f32; 2]> {
    const STEPS: usize = 60;
    let beyond = |end: [f64; 2], inside: [f64; 2]| [0, 1].map(|i| 2.0 * end[i] - inside[i]);
    let last = through.len() - 1;
    let mut points = vec![beyond(through[0], through[1])];
    points.extend_from_slice(through);
    points.push(beyond(through[last], through[last - 1]));
    let mut curve = Vec::new();
    for p in points.windows(4) {
        let mut t = [0.0; 4];
        for i in 1..4 {
            let step = (p[i][0] - p[i - 1][0]).hypot(p[i][1] - p[i - 1][1]);
            t[i] = t[i - 1] + step.max(1e-6).sqrt();
        }
        for step in 0..STEPS {
            let u = t[1] + (t[2] - t[1]) * step as f64 / STEPS as f64;
            let between = |a: [f64; 2], b: [f64; 2], ta: f64, tb: f64| {
                [0, 1].map(|i| ((tb - u) * a[i] + (u - ta) * b[i]) / (tb - ta))
            };
            let a = [0, 1, 2].map(|i| between(p[i], p[i + 1], t[i], t[i + 1]));
            let b = [0, 1].map(|i| between(a[i], a[i + 1], t[i], t[i + 2]));
            curve.push(between(b[0], b[1], t[1], t[2]).map(|c| c as f32));
        }
    }
    curve.push(through[last].map(|c| c as f32));
    curve
}

#[cfg(not(target_os = "macos"))]
fn main() {}
