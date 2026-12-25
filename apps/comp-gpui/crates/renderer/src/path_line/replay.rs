//! Plays the /dash values of a recorded run through `PathState` with the HUD's camera rig at a
//! fixed frame rate and measures the ribbon as it would be drawn.
//!
//! RIBBON_REPLAY=run.wpilog:900:960[,more.wpilog:FROM:TO] [RIBBON_EVENTS=1] [RIBBON_FPS=60] \
//!     cargo test --release -p renderer --lib path_line::replay -- --ignored --nocapture

use bevy::mesh::VertexAttributeValues;
use camera_rig::{CameraRig, Mode, RigInput, RobotPose};
use dash_core::dash::replay::Replay;
use dash_core::dash::{DriveState, PathShown};

use super::cover::{Cover, field_points};
use super::*;

/// A path at least this long ahead of the robot is one the ribbon should show.
const SHOWN_M: f64 = 0.8;
const BLINK_SHARE: f64 = 0.5;
/// A path that comes this long before the ribbon fades, or this long after, is one it fades for.
const VALID_BEFORE_S: f64 = 0.15;
const VALID_AFTER_S: f64 = 0.1;
const SHOWN_BEFORE_S: f64 = 0.5;
/// A ribbon that is not back by then is gone, not blinking.
const BACK_WITHIN_S: f64 = 1.0;
const FIELD_MARGIN_M: f64 = 3.0;
const MIDDLE_EVERY_M: f64 = 0.1;
const MOST_STEP_M: f64 = 3.0;
/// A point this near the robot that moves this far sideways from one frame to the next is a jump
/// anyone watching sees, and jumps closer together than `SEEN_TOGETHER_S` are seen as one.
const SEEN_WITHIN_M: f64 = 3.0;
const SEEN_M: f64 = 0.15;
const SEEN_BIG_M: f64 = 0.3;
const SEEN_TOGETHER_S: f64 = 0.25;
/// The far end pumps when it moves back by more than this so soon after it last turned around.
const PUMP_M: f64 = 1.0;
const PUMP_WITHIN_S: f64 = 0.5;
/// Beyond this from the start, nobody sees the end move.
const PUMP_REACH_M: f64 = 4.0;
/// Narrower than this the ribbon looks pinched to a point, and than this pinched on one side.
const PINCHED_M: f64 = 0.1;
const HALF_WIDTH_M: f64 = 0.35;
const HUBS: [Point; 2] = [[4.625, 4.035], [11.915, 4.035]];
const HUB_HALF_M: f64 = 0.597;
/// A plan this old still accounts for what is drawn.
const RECENT_S: f64 = 0.3;
const STRAY_M: f64 = 0.5;
/// The ribbon shows a plan once all of it lies this near to it.
const MATCHED_M: f64 = 0.25;
const MATCHED_SHARE: f64 = 0.85;
/// The robot covers this much of a plan.
const COVERED_M: f64 = 0.45;

struct Frame {
    t: f64,
    ai: bool,
    /// The ribbon's own opacity, without the rig's.
    share: f64,
    waiting: bool,
    remaining: f64,
    flipped: bool,
    /// The area of the triangles that are drawn inside out, in square meters.
    flipped_m2: f64,
    detached: Option<f64>,
    /// How far from its start the ribbon is drawn.
    reach: Option<f64>,
    /// The least width of the ribbon between its start and where its end fades and tapers, the
    /// whole of what is drawn counted, so that a part another covers is not narrow.
    narrowest: Option<f64>,
    middle: Vec<Point>,
    raw: Vec<Point>,
    valid: bool,
    robot: Option<Point>,
    pose: Option<Point>,
    cpu_us: f64,
    rows: usize,
}

#[test]
#[ignore = "needs RIBBON_REPLAY recordings"]
fn replay() {
    let windows = std::env::var("RIBBON_REPLAY").expect("RIBBON_REPLAY=FILE:FROM:TO[,...]");
    let fps: f64 = std::env::var("RIBBON_FPS")
        .ok()
        .and_then(|fps| fps.parse().ok())
        .unwrap_or(60.0);
    let events = std::env::var_os("RIBBON_EVENTS").is_some();
    let mut columns = Vec::new();
    for window in windows.split(',') {
        let mut parts = window.rsplitn(3, ':');
        let to: f64 = parts.next().and_then(|s| s.parse().ok()).expect("TO");
        let from: f64 = parts.next().and_then(|s| s.parse().ok()).expect("FROM");
        let file = parts.next().expect("FILE");
        let frames = play(std::path::Path::new(file), from, to, fps);
        let name = std::path::Path::new(file)
            .file_stem()
            .map_or(String::new(), |stem| stem.to_string_lossy().into_owned());
        columns.push((format!("{name} {from}-{to}"), measure(&frames, events)));
    }
    let width = columns
        .iter()
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0)
        + 2;
    print!("{:34}", "");
    for (name, _) in &columns {
        print!("{name:>width$}");
    }
    println!();
    for (row, (key, _)) in columns[0].1.iter().enumerate() {
        print!("{key:34}");
        for (_, values) in &columns {
            print!("{:>width$}", values[row].1);
        }
        println!();
    }
}

fn play(file: &std::path::Path, from: f64, to: f64, fps: f64) -> Vec<Frame> {
    let replay = Replay::open(file).expect("a readable wpilog");
    let mut at_us = replay.start_us + (from * 1e6) as i64;
    let mut model = replay.model_at(at_us);
    let mut rig = CameraRig::default();
    let mut state = PathState::default();
    let mut mesh: Option<Mesh> = None;
    let mut sent: Option<Vec<[f32; 2]>> = None;
    let mut last_mode = None;
    let dt = 1.0 / fps;
    let mut frames = Vec::new();
    for index in 0..((to - from) * fps).round() as usize {
        let t = from + index as f64 * dt;
        let to_us = replay.start_us + (t * 1e6) as i64;
        replay.advance(&mut model, at_us, to_us);
        at_us = to_us;
        let robot = model.robot();
        let mode = match robot.state {
            None | Some(DriveState::Parked | DriveState::Test) => Mode::Parked,
            Some(DriveState::Human) => Mode::Human,
            Some(DriveState::Auto | DriveState::Fsd) => Mode::Ai,
            Some(DriveState::Hold) => last_mode.unwrap_or(Mode::Ai),
            Some(DriveState::Fault) => last_mode.unwrap_or(Mode::Human),
            Some(DriveState::Estop) => last_mode.unwrap_or(Mode::Parked),
        };
        last_mode = robot.state.map(|_| mode);
        let path = match model.path_shown() {
            PathShown::Rolling(points) => points,
            _ => Vec::new(),
        };
        let clock = cpu_time();
        if sent.as_ref() != Some(&path) {
            state.set_points(&path, true);
            sent = Some(path.clone());
        }
        let view = rig.advance(
            dt,
            &RigInput {
                pose: robot.pose.map(|p| RobotPose {
                    x: p.x,
                    y: p.y,
                    heading: p.heading,
                }),
                pose_trusted: robot.pose_is_live,
                is_red: robot.is_red,
                mode,
            },
        );
        let pose = view
            .robot
            .map(|RobotPose { x, y, heading }| Pose { x, y, heading });
        state.step(dt, pose);
        if let Some(built) = state.ribbon.mesh.take() {
            mesh = Some(built);
        }
        let cpu_us = (cpu_time() - clock) * 1e6;
        let ribbon = &state.ribbon;
        let share = ribbon.presence * ribbon.remaining;
        let raw: Vec<Point> = path
            .iter()
            .map(|p| [f64::from(p[0]), f64::from(p[1])])
            .collect();
        let robot_at = pose.map(|p| [p.x, p.y]);
        let mut frame = Frame {
            t,
            ai: mode == Mode::Ai,
            share,
            waiting: state.waiting.is_some(),
            remaining: ribbon.remaining,
            flipped: false,
            flipped_m2: 0.0,
            detached: None,
            reach: None,
            narrowest: None,
            middle: Vec::new(),
            valid: robot_at.is_some_and(|at| ahead(&plausible(&raw), at) >= SHOWN_M),
            raw,
            robot: robot_at,
            pose: robot.pose.map(|p| [p.x, p.y]),
            cpu_us,
            rows: 0,
        };
        if let (Some(mesh), true) = (&mesh, share * view.path.opacity > 0.0) {
            look_at(&mut frame, ribbon, mesh, pose);
        }
        frames.push(frame);
    }
    frames
}

/// Seconds this thread has run, so that other work on a busy machine does not count.
fn cpu_time() -> f64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to write.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    now.tv_sec as f64 + now.tv_nsec as f64 * 1e-9
}

fn look_at(frame: &mut Frame, ribbon: &Ribbon, mesh: &Mesh, pose: Option<Pose>) {
    let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!("uvs");
    };
    let Some(Indices::U32(indices)) = mesh.indices() else {
        panic!("indices");
    };
    let positions = field_points(mesh);
    let (start, end) = (ribbon.start.unwrap_or(0.0), ribbon.end());
    frame.reach = Some(end - start);
    let shown = |v: u32| (start - 1e-6..=end + 1e-6).contains(&f64::from(uvs[v as usize][0]));
    let (mut one_way, mut other_way) = ((0, 0.0), (0, 0.0));
    for triangle in indices.chunks(3).filter(|t| t.iter().all(|&v| shown(v))) {
        let [a, b, c] = [0, 1, 2].map(|k| positions[triangle[k] as usize]);
        let area = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0;
        if area > 1e-9 {
            one_way = (one_way.0 + 1, one_way.1 + area);
        } else if area < -1e-9 {
            other_way = (other_way.0 + 1, other_way.1 - area);
        }
    }
    let fewer = if one_way.0 < other_way.0 {
        one_way
    } else {
        other_way
    };
    frame.flipped = fewer.0 > 0;
    frame.flipped_m2 = fewer.1;
    let row = SPANS_ACROSS + 1;
    frame.rows = positions.len() / row;
    let alongs: Vec<f64> = (0..frame.rows)
        .map(|r| f64::from(uvs[r * row][0]))
        .collect();
    let faint = fade(start, end);
    // The robot stands on what is cut off before the start.
    let cover = Cover::new(&positions, |r| (start - WIDTH_M..=end).contains(&alongs[r]));
    frame.narrowest = (0..frame.rows)
        .filter(|&r| (start..end - faint).contains(&alongs[r]))
        .map(|r| {
            let across = gap(positions[r * row], positions[r * row + SPANS_ACROSS]);
            if across > 0.9 * WIDTH_M {
                across
            } else {
                cover.width_at(positions[r * row + SPANS_ACROSS / 2])
            }
        })
        .min_by(f64::total_cmp);
    let middle_at = |at: f64| {
        let next = alongs.partition_point(|&a| a < at).clamp(1, frame.rows - 1);
        let (a, b) = (
            positions[(next - 1) * row + SPANS_ACROSS / 2],
            positions[next * row + SPANS_ACROSS / 2],
        );
        let t =
            ((at - alongs[next - 1]) / (alongs[next] - alongs[next - 1]).max(1e-9)).clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    };
    frame.middle = (0..)
        .map(|k| start + k as f64 * MIDDLE_EVERY_M)
        .take_while(|&at| at <= end)
        .map(middle_at)
        .collect();
    if let (Some(pose), Some(&first)) = (pose, frame.middle.first()) {
        frame.detached = Some(pose.distance_to(first));
    }
}

fn plausible(raw: &[Point]) -> Vec<Point> {
    let on_field = |p: &Point| {
        (-FIELD_MARGIN_M..frame::FIELD_LENGTH_M + FIELD_MARGIN_M).contains(&p[0])
            && (-FIELD_MARGIN_M..frame::FIELD_WIDTH_M + FIELD_MARGIN_M).contains(&p[1])
    };
    let mut kept: Vec<Point> = Vec::new();
    for &point in raw {
        if !on_field(&point)
            || kept
                .last()
                .is_some_and(|&last| gap(last, point) > MOST_STEP_M)
        {
            break;
        }
        kept.push(point);
    }
    kept
}

fn gap(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn from_nearest(raw: &[Point], at: Point) -> &[Point] {
    let nearest = (0..raw.len())
        .min_by(|&a, &b| gap(raw[a], at).total_cmp(&gap(raw[b], at)))
        .unwrap_or(0);
    &raw[nearest.min(raw.len())..]
}

/// How far from `at` the path goes, so that a robot that stands still has none.
fn ahead(raw: &[Point], at: Point) -> f64 {
    from_nearest(raw, at)
        .iter()
        .map(|&p| gap(p, at))
        .fold(0.0, f64::max)
}

fn to_line(p: Point, line: &[Point]) -> f64 {
    match line {
        [] => f64::NAN,
        [only] => gap(*only, p),
        _ => line
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let d = [b[0] - a[0], b[1] - a[1]];
                let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1])
                    / (d[0] * d[0] + d[1] * d[1]).max(1e-12))
                .clamp(0.0, 1.0);
                gap(p, [a[0] + d[0] * t, a[1] + d[1] * t])
            })
            .fold(f64::INFINITY, f64::min),
    }
}

fn heading(line: &[Point], reach: f64) -> Option<f64> {
    let first = *line.first()?;
    let far = line.iter().find(|&&p| gap(p, first) >= reach)?;
    Some((far[1] - first[1]).atan2(far[0] - first[0]))
}

fn opposed(a: f64, b: f64) -> bool {
    let d = (a - b).rem_euclid(std::f64::consts::TAU);
    d > std::f64::consts::FRAC_PI_2 && d < 3.0 * std::f64::consts::FRAC_PI_2
}

fn percentile(values: &[f64], share: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

struct Seen {
    least: f64,
    last: f64,
    events: Vec<f64>,
}

impl Seen {
    fn new(least: f64) -> Self {
        Self {
            least,
            last: f64::NEG_INFINITY,
            events: Vec::new(),
        }
    }

    fn add(&mut self, t: f64, jump: f64) {
        if jump <= self.least {
            return;
        }
        if t - self.last > SEEN_TOGETHER_S {
            self.events.push(t);
        }
        self.last = t;
    }
}

/// How often the far end turned around by more than `PUMP_M` within `PUMP_WITHIN_S` of the turn
/// before, and when.
fn pumps(frames: &[Frame]) -> Vec<f64> {
    let mut turns: Vec<f64> = Vec::new();
    let mut farthest: Option<(f64, f64)> = None;
    let mut direction = 0.0;
    for f in frames {
        let Some(reach) = f.reach.map(|reach| reach.min(PUMP_REACH_M)) else {
            (farthest, direction) = (None, 0.0);
            continue;
        };
        let Some((at, was)) = farthest else {
            farthest = Some((f.t, reach));
            continue;
        };
        let moved = reach - was;
        if direction != 0.0 && moved * direction >= 0.0 {
            farthest = Some((f.t, reach));
        } else if moved.abs() > PUMP_M {
            if direction != 0.0 {
                turns.push(at);
            }
            direction = moved.signum();
            farthest = Some((f.t, reach));
        }
    }
    turns
        .windows(2)
        .filter(|pair| pair[1] - pair[0] < PUMP_WITHIN_S)
        .map(|pair| pair[1])
        .collect()
}

fn planned(raw: &[Point]) -> Option<Centerline> {
    let raw: Vec<[f32; 2]> = raw.iter().map(|p| p.map(|v| v as f32)).collect();
    Centerline::new_curved(&raw)
}

fn in_a_hub(p: Point) -> bool {
    HUBS.iter()
        .any(|hub| (0..2).all(|axis| (p[axis] - hub[axis]).abs() < HUB_HALF_M))
}

/// In how many frames, and in how many places in all, the ribbon is drawn in a hub that no recent
/// plan enters, and the same for places off every recent plan.
fn strays(frames: &[Frame]) -> [(usize, usize); 2] {
    let mut plans: Vec<(f64, &[Point], Vec<Point>)> = Vec::new();
    let mut found = [(0, 0); 2];
    for f in frames {
        if let Some(last) = plans.last_mut() {
            last.0 = f.t;
        }
        if f.raw.len() > 1 && plans.last().is_none_or(|&(_, raw, _)| raw != f.raw) {
            let line = planned(&f.raw).map_or_else(Vec::new, |line| line.points);
            plans.push((f.t, &f.raw, line));
        }
        plans.retain(|(until, ..)| f.t - until < RECENT_S);
        let lines = || plans.iter().map(|(.., line)| line);
        let no_plan_enters = !lines().flatten().any(|&p| in_a_hub(p));
        let is_off_all = |p| lines().all(|line| line.is_empty() || to_line(p, line) > STRAY_M);
        let counts = [
            (f.middle.iter())
                .filter(|&&p| no_plan_enters && in_a_hub(p))
                .count(),
            f.middle.iter().filter(|&&p| is_off_all(p)).count(),
        ];
        for (found, count) in found.iter_mut().zip(counts) {
            *found = (found.0 + usize::from(count > 0), found.1 + count);
        }
    }
    found
}

/// From when a very different plan came until the ribbon showed only the newest.
struct Takeover {
    t: f64,
    seconds: f64,
    shortest: f64,
}

fn takeovers(frames: &[Frame]) -> Vec<Takeover> {
    let long = |points: &[Point]| points.windows(2).fold(0.0, |sum, w| sum + gap(w[0], w[1]));
    let dt = frames[1].t - frames[0].t;
    let mut found = Vec::new();
    let mut last: Option<(f64, &[Point], Centerline)> = None;
    let mut open: Option<Takeover> = None;
    let mut was_shown = false;
    for f in frames {
        let [x, y] = f.robot.unwrap_or_default();
        let robot = Pose { x, y, heading: 0.0 };
        if last.as_ref().is_none_or(|&(_, raw, _)| raw != f.raw)
            && let Some(line) = planned(&f.raw)
        {
            let is_very_different = |before: &Centerline| {
                let shown = [before.find(robot), before.length()];
                before
                    .bend_into(&line, shown[0], shown[1], JUMP_M)
                    .is_none_or(|bend| before.sweeps(&line, &bend, shown))
            };
            if open.is_none()
                && was_shown
                && f.valid
                && let Some((t, _, before)) = &last
                && f.t - t < RECENT_S
                && is_very_different(before)
            {
                open = Some(Takeover {
                    t: f.t,
                    seconds: 0.0,
                    shortest: f64::INFINITY,
                });
            }
            last = Some((f.t, &f.raw, line));
        }
        was_shown = f.share >= 0.9;
        if f.raw.len() < 2 {
            open = None;
        }
        let (Some(takeover), Some((.., line))) = (&mut open, &last) else {
            continue;
        };
        let drawn = long(&f.middle);
        takeover.shortest = takeover.shortest.min(drawn);
        let ahead = line.length() - line.find(robot) - COVERED_M;
        let is_on = (f.middle.iter()).all(|&p| to_line(p, &line.points) < MATCHED_M);
        if is_on && drawn > MATCHED_SHARE * ahead {
            takeover.seconds = f.t - takeover.t + dt;
            found.extend(open.take());
        }
    }
    found
}

fn measure(frames: &[Frame], events: bool) -> Vec<(&'static str, String)> {
    let fps = 1.0 / (frames[1].t - frames[0].t);
    let back = |s: f64| (s * fps).round() as usize;
    let index_at = |t: f64| frames.partition_point(|f| f.t < t);
    let shown: Vec<&Frame> = frames.iter().filter(|f| !f.middle.is_empty()).collect();
    let flipped = shown.iter().filter(|f| f.flipped).count();
    let detached: Vec<f64> = shown.iter().filter_map(|f| f.detached).collect();

    let (mut near, mut far) = (Vec::new(), Vec::new());
    let mut seen = [Seen::new(SEEN_M), Seen::new(SEEN_BIG_M)];
    let mut compared_s = 0.0;
    let within = (SEEN_WITHIN_M / MIDDLE_EVERY_M).round() as usize + 1;
    for pair in frames.windows(2) {
        let [a, b] = [&pair[0], &pair[1]];
        if a.share < 0.5 || b.share < 0.5 || a.middle.len() < 2 || b.middle.len() < 2 {
            continue;
        }
        compared_s += b.t - a.t;
        let jumps: Vec<f64> = b.middle.iter().map(|&p| to_line(p, &a.middle)).collect();
        let close = jumps
            .iter()
            .take(within.min(a.middle.len()))
            .fold(0.0, |m: f64, &j| m.max(j));
        for seen in &mut seen {
            seen.add(b.t, close);
        }
        near.push(jumps.iter().take(11).fold(0.0, |m: f64, &j| m.max(j)));
        if events && near[near.len() - 1] > 0.15 {
            println!("near jump at {:.2} s: {:.2} m", b.t, near[near.len() - 1]);
        }
        far.push(jumps.iter().skip(11).fold(0.0, |m: f64, &j| m.max(j)));
    }

    let mut off = Vec::new();
    let (mut truth, mut truth_raw) = (Vec::new(), Vec::new());
    let (mut motions, mut wrong, mut wrong_raw) = (0, 0, 0);
    for f in frames {
        let (Some(robot), true) = (f.robot, f.share >= 0.5 && f.middle.len() >= 2 && f.valid)
        else {
            continue;
        };
        let raw = plausible(&f.raw);
        let raw = from_nearest(&raw, robot);
        if raw.len() < 2 {
            continue;
        }
        off.push(
            f.middle
                .iter()
                .take(16)
                .map(|&p| to_line(p, raw))
                .fold(0.0, f64::max),
        );
        if !f.ai {
            continue;
        }
        let (Some(now), Some(later)) = (
            f.pose,
            frames.get(index_at(f.t + 1.0)).and_then(|later| later.pose),
        ) else {
            continue;
        };
        if gap(now, later) > 0.3 {
            truth.push(to_line(later, &f.middle));
            truth_raw.push(to_line(later, raw));
        }
        let soon = frames.get(index_at(f.t + 0.4)).and_then(|soon| soon.pose);
        if let (Some(soon), Some(drawn)) = (soon, heading(&f.middle, 0.4))
            && gap(now, soon) > 0.25
        {
            let moved = (soon[1] - now[1]).atan2(soon[0] - now[0]);
            motions += 1;
            wrong += usize::from(opposed(drawn, moved));
            if events && opposed(drawn, moved) {
                let raw_heading = heading(raw, 0.4).unwrap_or(f64::NAN);
                println!(
                    "wrong way at {:.2} s: drawn {:.0}, raw {:.0}, moved {:.0} deg",
                    f.t,
                    drawn.to_degrees(),
                    raw_heading.to_degrees(),
                    moved.to_degrees()
                );
            }
            wrong_raw += usize::from(heading(raw, 0.4).is_some_and(|h| opposed(h, moved)));
        }
    }

    let mut blinks = Vec::new();
    for i in 1..frames.len() {
        let f = &frames[i];
        if !(f.share < BLINK_SHARE && frames[i - 1].share >= BLINK_SHARE) {
            continue;
        }
        let shown_from = i.saturating_sub(back(SHOWN_BEFORE_S));
        let around =
            i.saturating_sub(back(VALID_BEFORE_S))..(i + back(VALID_AFTER_S)).min(frames.len());
        let back_by = (i + back(BACK_WITHIN_S)).min(frames.len());
        if frames[around].iter().any(|f| f.valid)
            && frames[shown_from..i].iter().any(|f| f.share >= 0.9)
            && frames[i..back_by].iter().any(|f| f.share >= BLINK_SHARE)
        {
            let lowest = frames[i..]
                .iter()
                .take_while(|f| f.share < BLINK_SHARE)
                .fold(1.0, |m: f64, f| m.min(f.share));
            let cause = if frames[shown_from..=i].iter().any(|f| f.waiting) {
                "fade through"
            } else if f.remaining < 0.99 {
                "stub"
            } else {
                "no path"
            };
            blinks.push((f.t, lowest, cause));
        }
    }
    let narrower = |least: f64| {
        shown
            .iter()
            .filter(|f| f.narrowest.is_some_and(|width| width < least))
            .count()
    };
    if events {
        for f in &shown {
            if let Some(width) = f.narrowest.filter(|&width| width < HALF_WIDTH_M) {
                println!("narrow at {:.2} s: {:.1} cm", f.t, 100.0 * width);
            }
        }
        for (t, lowest, cause) in &blinks {
            println!("blink at {t:.2} s to {lowest:.2}: {cause}");
        }
        for f in frames.iter().filter(|f| f.flipped) {
            println!("flipped at {:.2} s, {:.3} cm2", f.t, f.flipped_m2 * 1e4);
        }
        for f in frames
            .iter()
            .filter(|f| f.detached.is_some_and(|d| d > 0.2))
        {
            println!(
                "detached at {:.2} s by {:.2} m, shown {:.2}",
                f.t,
                f.detached.unwrap_or(0.0),
                f.share
            );
        }
    }

    let pumps = pumps(frames);
    if events {
        for t in &seen[0].events {
            println!("seen jump at {t:.2} s");
        }
        for t in &pumps {
            println!("pump at {t:.2} s");
        }
    }
    let per_minute =
        |events: &[f64]| format!("{:.1}", events.len() as f64 / (compared_s / 60.0).max(1e-9));

    let [hub, stray] = strays(frames);
    let of_strays = |(frames, places): (usize, usize)| format!("{frames} / {places}");
    let takeovers = takeovers(frames);
    if events {
        for Takeover {
            t,
            seconds,
            shortest,
        } in &takeovers
        {
            let ms = 1e3 * seconds;
            println!("takeover at {t:.2} s in {ms:.0} ms, shortest {shortest:.2} m");
        }
    }
    let of_takeovers = |value: fn(&Takeover) -> f64, shares: [f64; 3], decimals: usize| {
        let values: Vec<f64> = takeovers.iter().map(value).collect();
        shares
            .map(|share| format!("{:.decimals$}", percentile(&values, share)))
            .join(" / ")
    };

    let cpu: Vec<f64> = frames.iter().map(|f| f.cpu_us).collect();
    let mean = cpu.iter().sum::<f64>() / cpu.len() as f64;
    let cm = |v: f64| format!("{:.1}", 100.0 * v);
    let share = |n: usize, of: usize| format!("{:.2}", 100.0 * n as f64 / of.max(1) as f64);
    vec![
        ("frames shown", format!("{}/{}", shown.len(), frames.len())),
        ("in a hub, frames / places", of_strays(hub)),
        ("off every plan, frames / places", of_strays(stray)),
        ("takeovers", takeovers.len().to_string()),
        (
            "  ms until as planned p50/90/max",
            of_takeovers(|t| 1e3 * t.seconds, [0.5, 0.9, 1.0], 0),
        ),
        (
            "  shortest m min / p10 / p50",
            of_takeovers(|t| t.shortest, [0.0, 0.1, 0.5], 2),
        ),
        ("seen jumps > 15 cm / min", per_minute(&seen[0].events)),
        ("seen jumps > 30 cm / min", per_minute(&seen[1].events)),
        ("end pumps > 1 m / min", per_minute(&pumps)),
        (
            "narrower than 10 cm frames %",
            share(narrower(PINCHED_M), shown.len()),
        ),
        (
            "narrower than 35 cm frames %",
            share(narrower(HALF_WIDTH_M), shown.len()),
        ),
        ("flipped-triangle frames %", share(flipped, shown.len())),
        (
            "  over 1 cm2 %",
            share(
                shown.iter().filter(|f| f.flipped_m2 > 1e-4).count(),
                shown.len(),
            ),
        ),
        (
            "  most flipped cm2",
            format!(
                "{:.2}",
                shown.iter().map(|f| f.flipped_m2 * 1e4).fold(0.0, f64::max)
            ),
        ),
        (
            "detached > 5 cm frames %",
            share(detached.iter().filter(|&&d| d > 0.05).count(), shown.len()),
        ),
        (
            "detached worst m",
            format!(
                "{:.2}",
                detached.iter().fold(f64::NEG_INFINITY, |m, &d| m.max(d))
            ),
        ),
        (
            "near jump p99 / max cm",
            format!(
                "{} / {}",
                cm(percentile(&near, 0.99)),
                cm(percentile(&near, 1.0))
            ),
        ),
        (
            "far jump p99 / max cm",
            format!(
                "{} / {}",
                cm(percentile(&far, 0.99)),
                cm(percentile(&far, 1.0))
            ),
        ),
        ("off own target 1.5 m p95 cm", cm(percentile(&off, 0.95))),
        ("blinks", blinks.len().to_string()),
        ("FSD to 1 s later p90 cm", cm(percentile(&truth, 0.9))),
        ("  raw prediction p90 cm", cm(percentile(&truth_raw, 0.9))),
        ("FSD wrong direction %", share(wrong, motions)),
        ("  raw prediction %", share(wrong_raw, motions)),
        (
            "path CPU mean / p50 / p99 us",
            format!(
                "{mean:.0} / {:.0} / {:.0}",
                percentile(&cpu, 0.5),
                percentile(&cpu, 0.99)
            ),
        ),
        ("max frame us", format!("{:.0}", percentile(&cpu, 1.0))),
        (
            "most mesh rows",
            frames.iter().map(|f| f.rows).max().unwrap_or(0).to_string(),
        ),
    ]
}
