//! Runs comp-renderer in real time against a stand-in for the host that paints at a fixed refresh
//! rate, and reports how evenly new frames reach those paints, with the renderer's CPU and memory.
//!
//! cargo run --release -p renderer --example pace_bench -- [--replay FILE.wpilog] [--seconds 20]
//!     [--from S] [--fps 120] [--refresh 60] [--size 1920x1080] [--renderer PATH]
//!     [--drive: drive-sim's run in place of a replay] [--fuel: a map of made-up balls]
//!     [--wake [--moves-ms 500]]
//!     [renderer flags such as --robot PATH --robot-far PATH --field PATH]
//!
//! Without `--replay` the robot stays parked. A replay loops once it ends. With `--wake` the robot
//! stands still on the field and moves for a moment every few seconds; paints count only while it
//! moves, from the first frame that shows it, which is timed.

#[cfg(target_os = "macos")]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(target_os = "macos")]
fn main() {
    bench::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod bench {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use dash_core::dash::model::{DashModel, ROBOTS_EXTRAPOLATE_MAX_US};
    use dash_core::dash::replay::Replay;
    use dash_core::dash::{Alliance, ContactKind, DriveState, PathShown};
    use drive_sim::fuel::Fuel;
    use drive_sim::{DURATION_S, DriveSim};
    use protocol::{
        Bumpers, DriveMode, FieldPose, OtherRobot, Painted, ROBOTS_VERSION, RobotContact, Robots,
        Scene, ToHost, ToProducer,
    };

    use super::common::FakeHost;

    pub fn main() {
        // The host paints on GPUI's main thread, which macOS runs at this class.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
        }
        let mut args = std::env::args().skip(1);
        let (mut size, mut fps, mut refresh) = ("1920x1080".to_string(), 120u32, 60.0f64);
        let (mut seconds, mut from) = (20.0f64, 0.0f64);
        let mut replay = None;
        let (mut wakes, mut moves_for) = (false, Duration::from_millis(500));
        let (mut drives, mut with_fuel) = (false, false);
        let mut flags = Vec::new();
        let mut renderer = std::env::current_exe()
            .unwrap()
            .with_file_name("../comp-renderer");
        while let Some(arg) = args.next() {
            let mut value = || args.next().expect("a value after the option");
            match arg.as_str() {
                "--size" => size = value(),
                "--fps" => fps = value().parse().unwrap(),
                "--refresh" => refresh = value().parse().unwrap(),
                "--seconds" => seconds = value().parse().unwrap(),
                "--from" => from = value().parse().unwrap(),
                "--replay" => replay = Some(PathBuf::from(value())),
                "--drive" => drives = true,
                "--fuel" => with_fuel = true,
                "--wake" => wakes = true,
                "--moves-ms" => moves_for = Duration::from_millis(value().parse().unwrap()),
                "--renderer" => renderer = value().into(),
                _ => flags.push(arg),
            }
        }
        let (width, height) = size.split_once('x').expect("size as WxH");
        let size = (width.parse().unwrap(), height.parse().unwrap());

        let sim = DriveSim::new(false);
        let fuel = with_fuel.then(|| Fuel::new(&sim));
        let mut sim_t = 0.0;
        let mut recorded = replay.map(|path| Recorded::open(&path, from));
        let mut host = FakeHost::launch(renderer.to_str().unwrap(), &flags);
        let pid = host.child.id();
        if let Some(recorded) = &mut recorded {
            for message in recorded.messages(from) {
                host.send(&message);
            }
        } else if wakes {
            host.send(&Wakes::drive(0.0));
        } else {
            host.send(&ToProducer::Drive(protocol::DriveState {
                mode: DriveMode::Parked,
                is_red: Some(false),
                pose: None,
                pose_trusted: false,
            }));
        }
        host.open(1, Scene::HeadsUp, size, fps);
        let ring = host.ring(1, Duration::from_secs(30));

        let period = Duration::from_secs_f64(1.0 / refresh);
        let warm_up = Duration::from_secs(3);
        let started = Instant::now();
        let mut measuring: Option<(Instant, Usage)> = None;
        let mut latest: Option<(u32, u64, u64)> = None;
        let mut shown_seq = 0u64;
        let mut stats = Stats::default();
        let mut paint = 0u64;
        let mut replay_t = from;
        let mut waking =
            wakes.then(|| Wakes::new(started + warm_up + Duration::from_secs(3), moves_for));
        loop {
            // As on a display, a refresh that has passed is not painted for later.
            let passed = started.elapsed().as_secs_f64() * refresh;
            paint = (paint + 1).max(passed.ceil() as u64);
            let due = started + period.mul_f64(paint as f64);
            loop {
                if let Some(waking) = &mut waking {
                    waking.start_if_due(&mut host);
                }
                let until = waking.as_ref().map_or(due, |waking| waking.next.min(due));
                let Some(message) = host.next(until) else {
                    if Instant::now() < due {
                        continue;
                    }
                    break;
                };
                match message {
                    ToHost::Frame {
                        generation,
                        slot,
                        seq,
                        tick_ms,
                        cpu_ms,
                        gpu_ms,
                        ready_us,
                        input_stamp,
                        ..
                    } if generation == ring.generation => {
                        if measuring.is_some() {
                            stats.frame(ready_us, tick_ms, cpu_ms, gpu_ms);
                            stats
                                .transport_ms
                                .push(protocol::now_us().saturating_sub(ready_us) as f64 / 1000.0);
                        }
                        if let Some(waking) = &mut waking {
                            waking.ready(seq, input_stamp, ready_us, gpu_ms);
                        }
                        latest = Some((slot, seq, ready_us));
                    }
                    ToHost::Status { message } => eprintln!("status: {message}"),
                    _ => {}
                }
            }
            let now = Instant::now();
            if measuring.is_none() && now - started >= warm_up {
                let usage = Usage::of(pid);
                measuring = Some((Instant::now(), usage));
                stats = Stats::default();
                continue;
            }
            if let Some((measured_from, _)) = measuring
                && now - measured_from >= Duration::from_secs_f64(seconds)
            {
                break;
            }
            let counts = measuring.is_some() && waking.as_ref().is_none_or(Wakes::is_moving);
            match latest.take() {
                Some((slot, seq, ready_us)) if seq > shown_seq => {
                    shown_seq = seq;
                    if counts {
                        stats.painted(now);
                        stats
                            .waited_ms
                            .push(protocol::now_us().saturating_sub(ready_us) as f64 / 1000.0);
                    }
                    if let Some(waking) = &mut waking {
                        waking.painted(seq);
                    }
                    host.send(&ToProducer::Ack {
                        view: 1,
                        generation: ring.generation,
                        slot,
                        seq,
                        painted: Some(Painted {
                            waited_us: protocol::now_us().saturating_sub(ready_us),
                            refresh_us: Some(period.as_micros() as u64),
                        }),
                    });
                }
                _ if counts => {
                    stats.paints += 1;
                    stats.repeated += 1;
                }
                _ => stats.last_painted = None,
            }
            if let Some(waking) = &mut waking {
                waking.move_on(&mut host);
            }
            let next = sim_t + period.as_secs_f64();
            if drives {
                for message in sim.messages(Some(sim_t), next) {
                    host.send(&message);
                }
            }
            if let Some(fuel) = &fuel
                && let Some(balls) = fuel.balls_20th(Some(sim_t), next)
            {
                host.send(&ToProducer::Fuel {
                    balls_20th: balls.to_vec(),
                });
            }
            sim_t = if next < DURATION_S { next } else { 0.0 };
            if let Some(recorded) = &mut recorded {
                replay_t += period.as_secs_f64();
                if replay_t >= recorded.end_s {
                    replay_t = from;
                    *recorded = Recorded::open(&recorded.path, from);
                }
                for message in recorded.messages(replay_t) {
                    host.send(&message);
                }
            }
        }
        let (measured_from, before) = measuring.unwrap();
        let wall = measured_from.elapsed().as_secs_f64();
        let after = Usage::of(pid);
        drop(host);
        stats.report(wall, refresh, &before, &after);
        if let Some(waking) = waking {
            waking.report();
        }
    }

    const STILL_FOR: Duration = Duration::from_millis(7_000);

    struct Wakes {
        next: Instant,
        moves_for: Duration,
        count: u32,
        x: f64,
        moving_since: Option<Instant>,
        started: Instant,
        stamp_us: u64,
        /// The first frame that shows the newest start, until it is painted.
        first: Option<u64>,
        ready_ms: Vec<f64>,
        gpu_ms: Vec<f64>,
        painted_ms: Vec<f64>,
    }

    impl Wakes {
        fn new(next: Instant, moves_for: Duration) -> Self {
            Self {
                next,
                moves_for,
                count: 0,
                x: 0.0,
                moving_since: None,
                started: next,
                stamp_us: u64::MAX,
                first: None,
                ready_ms: Vec::new(),
                gpu_ms: Vec::new(),
                painted_ms: Vec::new(),
            }
        }

        fn drive(x: f64) -> ToProducer {
            ToProducer::Drive(protocol::DriveState {
                mode: DriveMode::Human,
                is_red: Some(false),
                pose: Some(FieldPose {
                    x: 6.4 + 0.5 * x.sin(),
                    y: 3.3,
                    heading: 0.5,
                }),
                pose_trusted: true,
            })
        }

        fn is_moving(&self) -> bool {
            self.moving_since.is_some() && self.painted_ms.len() == self.count as usize
        }

        /// The pointer moves nothing, but the frame that shows the start echoes its stamp.
        fn start_if_due(&mut self, host: &mut FakeHost) {
            let now = Instant::now();
            if now < self.next {
                return;
            }
            self.count += 1;
            let jitter_us = u64::from(self.count) * 7_919 % 100_000;
            self.next = now + STILL_FOR + self.moves_for + Duration::from_micros(jitter_us);
            self.moving_since = Some(now);
            self.started = now;
            self.stamp_us = protocol::now_us();
            self.x += 0.05;
            host.send(&Self::drive(self.x));
            host.send(&ToProducer::Pointer(protocol::Pointer {
                view: 1,
                kind: protocol::PointerKind::Mouse,
                id: 0,
                phase: protocol::PointerPhase::Move,
                x: 1.0,
                y: 1.0,
                button: 0,
                mods: 0,
                wheel_x: 0.0,
                wheel_y: 0.0,
                magnify: 1.0,
                stamp: self.stamp_us,
            }));
        }

        fn move_on(&mut self, host: &mut FakeHost) {
            if let Some(since) = self.moving_since {
                if since.elapsed() >= self.moves_for {
                    self.moving_since = None;
                } else {
                    self.x += 0.05;
                    host.send(&Self::drive(self.x));
                }
            }
        }

        fn ready(&mut self, seq: u64, input_stamp: u64, ready_us: u64, gpu_ms: f32) {
            if input_stamp >= self.stamp_us {
                self.ready_ms
                    .push(ready_us.saturating_sub(self.stamp_us) as f64 / 1000.0);
                self.gpu_ms.push(f64::from(gpu_ms));
                self.first = Some(seq);
                self.stamp_us = u64::MAX;
            }
        }

        fn painted(&mut self, seq: u64) {
            if self.first.is_some_and(|first| seq >= first) {
                self.first = None;
                self.painted_ms
                    .push(self.started.elapsed().as_secs_f64() * 1000.0);
            }
        }

        fn report(mut self) {
            println!("starts {}", self.count);
            for (name, values) in [
                ("wake to ready", &mut self.ready_ms),
                ("wake gpu", &mut self.gpu_ms),
                ("wake to paint", &mut self.painted_ms),
            ] {
                println!("{name:>13} ms {}", summary(values));
            }
        }
    }

    #[derive(Default)]
    struct Stats {
        paints: u64,
        repeated: u64,
        last_ready_us: Option<u64>,
        last_painted: Option<Instant>,
        intervals_ms: Vec<f64>,
        painted_intervals_ms: Vec<f64>,
        tick_ms: Vec<f64>,
        cpu_ms: Vec<f64>,
        gpu_ms: Vec<f64>,
        transport_ms: Vec<f64>,
        waited_ms: Vec<f64>,
    }

    impl Stats {
        fn painted(&mut self, now: Instant) {
            self.paints += 1;
            if let Some(last) = self.last_painted.replace(now) {
                self.painted_intervals_ms
                    .push((now - last).as_secs_f64() * 1000.0);
            }
        }

        fn frame(&mut self, ready_us: u64, tick_ms: f32, cpu_ms: f32, gpu_ms: f32) {
            if let Some(last) = self.last_ready_us {
                self.intervals_ms
                    .push(ready_us.saturating_sub(last) as f64 / 1000.0);
            }
            self.last_ready_us = Some(ready_us);
            self.tick_ms.push(f64::from(tick_ms));
            self.cpu_ms.push(f64::from(cpu_ms));
            self.gpu_ms.push(f64::from(gpu_ms));
        }

        fn report(mut self, wall: f64, refresh: f64, before: &Usage, after: &Usage) {
            let frames = self.tick_ms.len();
            println!(
                "frames {frames} in {wall:.1} s ({:.1} fps), paints {} at {refresh} Hz, repeated {} ({:.2}%)",
                frames as f64 / wall,
                self.paints,
                self.repeated,
                100.0 * self.repeated as f64 / self.paints.max(1) as f64
            );
            let over = self.intervals_ms.iter().filter(|ms| **ms > 16.7).count();
            let late = self
                .intervals_ms
                .iter()
                .filter(|ms| **ms > 1.5 * 1000.0 / refresh)
                .count();
            println!("intervals over 16.7 ms {over}, over 1.5 refreshes {late}");
            for (name, values) in [
                ("interval", &mut self.intervals_ms),
                ("painted", &mut self.painted_intervals_ms),
                ("tick wall", &mut self.tick_ms),
                ("main cpu", &mut self.cpu_ms),
                ("gpu", &mut self.gpu_ms),
                ("to host", &mut self.transport_ms),
                ("at paint", &mut self.waited_ms),
            ] {
                println!("{name:>9} ms {}", summary(values));
            }
            let cpu = (after.cpu_s - before.cpu_s) / wall * 100.0;
            println!(
                "renderer cpu {cpu:.1}%, rss {:.0} MB, footprint {:.0} MB",
                after.rss_mb, after.footprint_mb
            );
        }
    }

    fn summary(values: &mut [f64]) -> String {
        if values.is_empty() {
            return "none".into();
        }
        values.sort_by(f64::total_cmp);
        let at = |share: f64| values[((values.len() - 1) as f64 * share).round() as usize];
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        format!(
            "mean {mean:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        )
    }

    struct Usage {
        cpu_s: f64,
        rss_mb: f64,
        footprint_mb: f64,
    }

    impl Usage {
        fn of(pid: u32) -> Self {
            let ps = Command::new("ps")
                .args(["-o", "cputime=,rss=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&ps.stdout);
            let mut fields = text.split_whitespace();
            let cpu_s = fields.next().map_or(0.0, parse_cputime);
            let rss_mb = fields
                .next()
                .and_then(|kb| kb.parse::<f64>().ok())
                .unwrap_or(0.0)
                / 1024.0;
            let footprint = Command::new("footprint")
                .arg(pid.to_string())
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default();
            let footprint_mb = footprint
                .split("Footprint: ")
                .nth(1)
                .and_then(|rest| {
                    let mut words = rest.split_whitespace();
                    let value: f64 = words.next()?.parse().ok()?;
                    Some(match words.next()? {
                        "GB" => value * 1024.0,
                        "KB" => value / 1024.0,
                        _ => value,
                    })
                })
                .unwrap_or(0.0);
            Self {
                cpu_s,
                rss_mb,
                footprint_mb,
            }
        }
    }

    fn parse_cputime(text: &str) -> f64 {
        text.split(':').fold(0.0, |total, part| {
            total * 60.0 + part.parse::<f64>().unwrap_or(0.0)
        })
    }

    struct Recorded {
        path: PathBuf,
        replay: std::sync::Arc<Replay>,
        model: DashModel,
        at_us: i64,
        end_s: f64,
        mode: Option<DriveMode>,
        sent: Option<(protocol::DriveState, Vec<[f32; 2]>)>,
        robots_sent: Option<(i64, u32, usize)>,
    }

    impl Recorded {
        fn open(path: &std::path::Path, from: f64) -> Self {
            let replay = Replay::open(path).expect("a readable wpilog");
            let at_us = replay.start_us + (from * 1e6) as i64;
            Self {
                path: path.to_owned(),
                model: replay.model_at(at_us),
                end_s: replay.duration_us() as f64 / 1e6,
                replay,
                at_us,
                mode: None,
                sent: None,
                robots_sent: None,
            }
        }

        fn messages(&mut self, t: f64) -> Vec<ToProducer> {
            let to_us = self.replay.start_us + (t * 1e6) as i64;
            self.replay.advance(&mut self.model, self.at_us, to_us);
            self.at_us = to_us;
            let robot = self.model.robot();
            let mode = match robot.state {
                None | Some(DriveState::Parked | DriveState::Test) => DriveMode::Parked,
                Some(DriveState::Human) => DriveMode::Human,
                Some(DriveState::Auto | DriveState::Fsd) => DriveMode::Ai,
                Some(DriveState::Hold) => self.mode.unwrap_or(DriveMode::Ai),
                Some(DriveState::Fault) => self.mode.unwrap_or(DriveMode::Human),
                Some(DriveState::Estop) => self.mode.unwrap_or(DriveMode::Parked),
            };
            self.mode = robot.state.map(|_| mode);
            let drive = protocol::DriveState {
                mode,
                is_red: robot.is_red,
                pose: robot.pose.map(|pose| FieldPose {
                    x: pose.x,
                    y: pose.y,
                    heading: pose.heading,
                }),
                pose_trusted: robot.pose_is_live,
            };
            let path = match self.model.path_shown() {
                PathShown::Rolling(points) => points,
                PathShown::AutoAhead | PathShown::Nothing => Vec::new(),
            };
            let mut messages = Vec::new();
            let before = self.sent.take();
            if before.as_ref().is_none_or(|(_, sent)| *sent != path) {
                messages.push(ToProducer::PlannedPath {
                    points: path.clone(),
                    rolling: true,
                });
            }
            if before.as_ref().is_none_or(|(sent, _)| *sent != drive) {
                messages.push(ToProducer::Drive(drive));
            }
            self.sent = Some((drive, path));

            let view = self.model.robots();
            let key = (
                self.model.robots_value().map_or(0, |value| value.server_us),
                (view.opacity * 1000.0) as u32,
                view.robots.len(),
            );
            if self.robots_sent != Some(key) {
                self.robots_sent = Some(key);
                let age_us = self
                    .model
                    .robots_value()
                    .map_or(0, |value| (self.model.now_us() - value.at_us).max(0))
                    as u64;
                let software = matches!(robot.state, Some(DriveState::Auto | DriveState::Fsd));
                messages.push(ToProducer::Robots(
                    if view.robots.is_empty() || view.opacity <= 0.0 {
                        Robots::none()
                    } else {
                        Robots {
                            version: ROBOTS_VERSION,
                            at_us: protocol::now_us().saturating_sub(age_us),
                            extrapolate_s: ROBOTS_EXTRAPOLATE_MAX_US as f32 / 1e6,
                            opacity: view.opacity,
                            robots: view
                                .robots
                                .iter()
                                .map(|robot| OtherRobot {
                                    id: robot.id,
                                    bumpers: match robot.alliance {
                                        Alliance::Red => Bumpers::Red,
                                        Alliance::Blue => Bumpers::Blue,
                                        _ => Bumpers::Unknown,
                                    },
                                    position: robot.wire.position_m(),
                                    velocity: robot.velocity_mps,
                                    heading: robot.heading_rad,
                                    sigma_m: robot.sigma_m as f32,
                                    confidence: robot.confidence.map(|c| c as f32),
                                    coasting: robot.coasting,
                                    contact: match robot.contact.filter(|_| software) {
                                        Some(ContactKind::Robot) => Some(RobotContact::Robot),
                                        Some(ContactKind::Partner) => Some(RobotContact::Partner),
                                        _ => None,
                                    },
                                })
                                .collect(),
                        }
                    },
                ));
            }
            messages
        }
    }
}
