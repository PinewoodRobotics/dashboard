//! Renders the heads-up view at the poses its look was designed with, for comparison with the
//! design's stills.
//!
//! cargo run --release -p renderer --example driving_look -- OUT_DIR [--size 1920x1080]
//!     [--only curve,busy,human,sharp,traffic] [--red | --blue]
//!     [renderer flags such as --robot PATH --field PATH]

#[cfg(any(target_os = "macos", windows))]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(any(target_os = "macos", windows))]
fn main() {
    use std::f64::consts::PI;
    use std::path::PathBuf;
    use std::time::Duration;

    use protocol::{
        Bumpers, DriveMode, DriveState, FieldPose, OtherRobot, ROBOTS_VERSION, RobotContact,
        Robots, Scene, ToProducer,
    };

    use common::FakeHost;

    struct Still {
        name: &'static str,
        mode: DriveMode,
        pose: [f64; 3],
        through: &'static [[f64; 2]],
        robots: &'static [OtherRobot],
    }
    const fn other(
        id: u8,
        bumpers: Bumpers,
        position: [f64; 2],
        heading: Option<f64>,
        sigma_m: f32,
        confidence: Option<f32>,
    ) -> OtherRobot {
        OtherRobot {
            id,
            bumpers,
            position,
            velocity: None,
            heading,
            sigma_m,
            confidence,
            coasting: false,
            contact: None,
        }
    }
    const TRAFFIC: &[OtherRobot] = &[
        OtherRobot {
            contact: Some(RobotContact::Robot),
            ..other(1, Bumpers::Red, [9.75, 2.95], Some(3.0), 0.05, Some(1.0))
        },
        other(2, Bumpers::Red, [8.4, 4.1], None, 0.25, Some(0.8)),
        OtherRobot {
            coasting: true,
            ..other(3, Bumpers::Blue, [10.9, 1.2], Some(0.6), 0.15, Some(0.9))
        },
        other(4, Bumpers::Unknown, [11.4, 5.9], None, 0.7, Some(0.3)),
        other(5, Bumpers::Blue, [8.4, 0.75], Some(0.0), 0.1, None),
        other(6, Bumpers::Red, [12.75, 4.0], Some(1.6), 0.08, Some(0.95)),
    ];
    const CURVE: &[[f64; 2]] = &[
        [7.1, 1.9],
        [8.5, 2.12],
        [9.8, 2.9],
        [10.45, 4.2],
        [10.1, 5.6],
        [8.8, 6.4],
    ];
    let stills = [
        Still {
            name: "curve",
            mode: DriveMode::Ai,
            pose: [7.1, 1.9, 0.12],
            through: CURVE,
            robots: &[],
        },
        Still {
            name: "busy",
            mode: DriveMode::Ai,
            pose: [8.2, 5.0, PI - 0.08],
            through: &[
                [8.2, 5.0],
                [7.0, 5.15],
                [5.8, 5.45],
                [4.6, 5.5],
                [3.3, 5.15],
                [2.5, 4.2],
                [2.4, 3.0],
            ],
            robots: &[],
        },
        Still {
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
            robots: &[],
        },
        Still {
            name: "sharp",
            mode: DriveMode::Ai,
            pose: [6.6, 1.9, 0.0],
            through: &[
                [6.6, 1.9],
                [7.6, 1.9],
                [8.6, 1.9],
                [8.65, 2.0],
                [8.65, 3.0],
                [8.65, 4.0],
                [8.5, 4.1],
                [7.9, 4.1],
                [7.8, 4.0],
                [7.9, 3.0],
                [9.0, 3.0],
                [10.5, 3.0],
            ],
            robots: &[],
        },
        Still {
            name: "traffic",
            mode: DriveMode::Ai,
            pose: [7.1, 1.9, 0.12],
            through: CURVE,
            robots: TRAFFIC,
        },
    ];

    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("usage: driving_look OUT_DIR [options]"));
    let mut size = "1920x1080".to_string();
    let mut only: Option<String> = None;
    let mut is_red = None;
    let mut flags: Vec<String> = ["--max-ahead", "1", "--step-hz", "60"]
        .map(String::from)
        .to_vec();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--size" => size = args.next().expect("a size"),
            "--only" => only = args.next(),
            "--red" => is_red = Some(true),
            "--blue" => is_red = Some(false),
            _ => flags.push(arg),
        }
    }
    let (width, height) = size.split_once('x').expect("size as WxH");
    let size = (width.parse().unwrap(), height.parse().unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let renderer = std::env::current_exe()
        .unwrap()
        .with_file_name("../comp-renderer");

    for still in stills {
        if only
            .as_ref()
            .is_some_and(|only| !only.split(',').any(|name| name == still.name))
        {
            continue;
        }
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        host.send(&ToProducer::PlannedPath {
            points: curve(still.through),
            rolling: false,
        });
        let [x, y, heading] = still.pose;
        host.send(&ToProducer::Drive(DriveState {
            mode: still.mode,
            is_red,
            pose: Some(FieldPose { x, y, heading }),
            pose_trusted: true,
        }));
        if !still.robots.is_empty() {
            host.send(&ToProducer::Robots(Robots {
                version: ROBOTS_VERSION,
                at_us: protocol::now_us(),
                extrapolate_s: 0.0,
                opacity: 1.0,
                robots: still.robots.to_vec(),
            }));
        }
        host.open(1, Scene::HeadsUp, size, 1000);
        let ring = host.ring(1, Duration::from_secs(30));
        let mut slot = 0;
        for _ in 0..90 {
            slot = host.frame(1, ring.generation, Duration::from_secs(60)).slot;
        }
        ring.read(slot)
            .save(&out.join(format!("{}.png", still.name)));
    }
}

/// A centripetal Catmull-Rom spline through the points, like the one in the design's script.
#[cfg(any(target_os = "macos", windows))]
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

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {}
