//! The middle of the ribbon that shows the planned path, as field coordinates: evenly sampled and
//! rounded off, so that a wide ribbon can follow it through sharp corners.

use dash_core::field::frame::{FIELD_LENGTH_M, FIELD_WIDTH_M};

const STEP_M: f64 = 0.02;
const SMOOTHING_M: f64 = 0.15;
/// Longer than any drive across the field; a garbled path must not exhaust memory.
const MAX_LENGTH_M: f64 = 40.0;
/// A path goes no farther off the field than a robot that is lost may think it is.
const OFF_FIELD_M: f64 = 2.0;
/// Farther than any robot drives in the 0.2 s from one point of a rolling path to the next.
const MOST_STEP_M: f64 = 4.0;
pub const ROBOT_HALF_M: f64 = 0.44;
/// How far the ribbon reaches in under the robot, whose bumper then covers the cut.
const TUCK_M: f64 = 0.12;
/// How much of the cut the side of the robot covers where it reaches past it.
const SIDE_TUCK_M: f64 = 0.03;
/// How far behind its front edge on the path the robot may have the cut.
const CUT_REACH_M: f64 = 0.9;
/// How strongly the cut avoids showing, against staying near the front of the robot. Enough for a
/// robot at 45 degrees, where each meter back hides 0.7 m more.
const HIDING: f64 = 2.0;
const ON_PATH_M: f64 = 0.5;
const COMPARE_M: f64 = 0.1;
/// Of the replans recorded, nearly all stray by less than 0.4 m, and the others by much more.
const MOST_STRAY_M: f64 = 0.5;
const MOST_LOST_M: f64 = 0.5;
/// The share of its length that a line has lost halfway through a turn by 90 degrees.
const LOST_IN_A_RIGHT_ANGLE: f64 = 0.29;
/// Two paths part at once if both lead this far, so that neither is just a stub under the robot,
/// about at a right angle to each other or more.
const PARTS_AT_ONCE_M: f64 = 0.38;
const PARTS_AT_ONCE_COS: f64 = 0.1;
const AT_ONCE_M: f64 = 1.0;
/// A robot that stands or creeps sends points this close together that scatter by centimeters in
/// every direction. Drawn, that noise twists a ribbon this wide into knots.
const STILL_M: f64 = 0.07;

pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub heading: f64,
}

impl Pose {
    /// How far the point is outside the sides of the robot, negative inside.
    pub fn distance_to(&self, [x, y]: Point) -> f64 {
        let (sin, cos) = self.heading.sin_cos();
        let (x, y) = (x - self.x, y - self.y);
        (x * cos + y * sin).abs().max((y * cos - x * sin).abs()) - ROBOT_HALF_M
    }

    /// Which part of the line through `point`, in meters along `direction`, the robot covers.
    /// Beside the robot it is empty, at the end nearer to it.
    pub fn covers(&self, point: Point, direction: Point, [from, to]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.heading.sin_cos();
        let (x, y) = (point[0] - self.x, point[1] - self.y);
        let [dx, dy] = direction;
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        for (at, change) in [
            (x * cos + y * sin, dx * cos + dy * sin),
            (y * cos - x * sin, dy * cos - dx * sin),
        ] {
            let half = ROBOT_HALF_M - SIDE_TUCK_M;
            let change = change.abs().max(1e-9) * if change < 0.0 { -1.0 } else { 1.0 };
            let (a, b) = ((-half - at) / change, (half - at) / change);
            low = low.max(a.min(b));
            high = high.min(a.max(b));
        }
        let middle = (low + high) / 2.0;
        [low.min(middle), high.max(middle)].map(|end| end.clamp(from, to))
    }
}

#[derive(Clone, Debug)]
pub struct Centerline {
    /// At least two.
    pub points: Vec<Point>,
    pub along: Vec<f64>,
    pub left: Vec<Point>,
}

impl Centerline {
    pub fn new(points: &[[f32; 2]]) -> Option<Self> {
        Some(Self::through(smooth(&resample(points, false)?)))
    }

    /// For points that lie far apart along a smooth drive, such as a rolling path's one every
    /// 0.2 s: the line is a spline through them, not straight from one to the next.
    pub fn new_curved(points: &[[f32; 2]]) -> Option<Self> {
        Some(Self::through(smooth(&resample(points, true)?)))
    }

    /// At least two points, as evenly spaced as they are to be drawn.
    pub fn through(points: Vec<Point>) -> Self {
        let along = distances(&points);
        Self::measured(points, along)
    }

    /// As many points as `along` has, which says how far along the line each one counts as.
    pub fn measured(points: Vec<Point>, along: Vec<f64>) -> Self {
        let last = points.len() - 1;
        let left: Vec<Point> = (0..=last)
            .map(|i| {
                let (a, b) = (points[i.saturating_sub(1)], points[(i + 1).min(last)]);
                let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2))
                    .sqrt()
                    .max(1e-12);
                [-(b[1] - a[1]) / length, (b[0] - a[0]) / length]
            })
            .collect();
        Self {
            points,
            along,
            left,
        }
    }

    pub fn length(&self) -> f64 {
        self.along[self.along.len() - 1]
    }

    pub fn at(&self, along: f64) -> Point {
        self.between(&self.points, along)
    }

    pub fn left_at(&self, along: f64) -> Point {
        let [x, y] = self.between(&self.left, along);
        let length = (x * x + y * y).sqrt().max(1e-12);
        [x / length, y / length]
    }

    fn between(&self, values: &[Point], along: f64) -> Point {
        let next = self.along.partition_point(|&a| a < along);
        if next == 0 {
            return values[0];
        }
        if next == values.len() {
            return values[next - 1];
        }
        let (a, b) = (values[next - 1], values[next]);
        let t = (along - self.along[next - 1]) / (self.along[next] - self.along[next - 1]);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    }

    pub fn find(&self, robot: Pose) -> f64 {
        self.nearest_ahead(0.0, robot, 0.01)
    }

    /// Where along the path the robot is, if it is on it, starting from where it was. Points far
    /// ahead count as farther away, so a path that crosses itself is not cut short at the crossing.
    pub fn follow(&self, travelled: f64, robot: Pose) -> f64 {
        self.nearest_ahead(travelled, robot, 0.25)
    }

    fn nearest_ahead(&self, travelled: f64, robot: Pose, skip_cost: f64) -> f64 {
        match self.nearest_from(travelled, [robot.x, robot.y], skip_cost) {
            (at, distance) if distance < ON_PATH_M => at,
            _ => travelled,
        }
    }

    /// The point nearest `to` from `travelled` on, as how far along it is and how far from `to`.
    pub fn nearest_from(&self, travelled: f64, to: Point, skip_cost: f64) -> (f64, f64) {
        const FREE_SKIP_M: f64 = 0.5;
        let mut best = (f64::INFINITY, f64::INFINITY, travelled);
        for (ends, along) in self.points.windows(2).zip(self.along.windows(2)) {
            if along[1] < travelled {
                continue;
            }
            let earliest = (travelled - along[0]).max(0.0) / (along[1] - along[0]);
            let (t, distance) = nearest(ends[0], ends[1], to, earliest);
            let at = along[0] + (along[1] - along[0]) * t;
            let cost = distance + skip_cost * (at - travelled - FREE_SKIP_M).max(0.0);
            if cost < best.0 {
                best = (cost, distance, at);
            }
        }
        (best.2, best.1)
    }

    /// Where to cut off a ribbon this wide so that the robot covers the cut: close to where the
    /// path leaves it, but with both corners of the cut under it as well.
    pub fn starts_at(&self, travelled: f64, robot: Pose, half_width: f64) -> f64 {
        if robot.distance_to(self.at(travelled)) > 0.0 {
            return travelled;
        }
        let front = self.leaves_robot_at(travelled, robot);
        let cost = |along: f64| {
            let (middle, left) = (self.at(along), self.left_at(along));
            let shows = [-half_width, half_width]
                .map(|aside| [0, 1].map(|axis| middle[axis] + left[axis] * aside))
                .map(|corner| robot.distance_to(corner) + TUCK_M)
                .into_iter()
                .fold(0.0, f64::max);
            HIDING * shows + (front - along).powi(2)
        };
        let steps = (front.min(CUT_REACH_M) / STEP_M) as usize;
        let costs: Vec<f64> = (0..=steps)
            .map(|i| cost(front - i as f64 * STEP_M))
            .collect();
        let best = (1..=steps).fold(0, |best, i| if costs[i] < costs[best] { i } else { best });
        let refined = if best > 0 && best < steps {
            let (before, after) = (costs[best - 1], costs[best + 1]);
            let bend = (before + after - 2.0 * costs[best]).max(1e-12);
            best as f64 + (before - after) / (2.0 * bend)
        } else {
            best as f64
        };
        front - refined * STEP_M
    }

    fn leaves_robot_at(&self, travelled: f64, robot: Pose) -> f64 {
        let mut before = (travelled, robot.distance_to(self.at(travelled)));
        let first = self.along.partition_point(|&along| along <= travelled);
        for (&point, &along) in self.points[first..].iter().zip(&self.along[first..]) {
            let distance = robot.distance_to(point);
            if distance > 0.0 {
                let t = -before.1 / (distance - before.1);
                let edge = before.0 + (along - before.0) * t;
                return (edge - TUCK_M).max(0.0);
            }
            before = (along, distance);
        }
        self.length()
    }

    /// Where on this path, drawn from `start` to `end`, each point of `new` comes from, so that
    /// one can bend into the other: from where `new` starts, matched by share of the length if it
    /// is shorter and by length if it is longer. None if `new` starts farther than `most` from
    /// this path.
    pub fn bend_into(&self, new: &Centerline, start: f64, end: f64, most: f64) -> Option<Bend> {
        let (from, distance) = self.nearest_from((start - ON_PATH_M).max(0.0), new.points[0], 0.01);
        if distance > most {
            return None;
        }
        // A shorter path draws in the far end of the one before; a longer one carries it on.
        let scale = ((end - from) / new.length().max(1e-9)).max(1.0);
        Some(Bend {
            origins: new
                .along
                .iter()
                .map(|&along| self.at((from + along * scale).min(end)))
                .collect(),
            from,
            scale,
        })
    }

    /// Whether halfway through `bend` into `new` the line would lie on ground that neither path
    /// crosses, or shrink to a stub because they lead in opposite directions.
    pub fn sweeps(&self, new: &Centerline, bend: &Bend, [start, end]: [f64; 2]) -> bool {
        let every = (COMPARE_M / STEP_M).round() as usize;
        let first = new.along.partition_point(|&a| a < bend.along_new(start));
        let compared = || (first..new.points.len()).step_by(every);
        let before: Vec<Point> = compared().map(|i| bend.origins[i]).collect();
        let after: Vec<Point> = compared().map(|i| new.points[i]).collect();
        let halfway: Vec<Point> = before
            .iter()
            .zip(&after)
            .map(|(a, b)| [0, 1].map(|axis| (a[axis] + b[axis]) / 2.0))
            .collect();
        let lost = |points: usize| {
            let [was, will_be, between] = [&before, &after, &halfway]
                .map(|line| distances(&line[..points]).last().copied().unwrap_or(0.0));
            let shorter = was.min(will_be);
            (shorter - between, shorter)
        };
        if lost(before.len()).0 > MOST_LOST_M {
            return true;
        }
        // What a longer path adds past the end of this one grows, which hides what the rest loses.
        let carried_on = bend.along_new(end) + STEP_M / 2.0;
        let both = compared()
            .take_while(|&i| new.along[i] < carried_on)
            .count();
        let (lost, of) = lost(both);
        if lost > MOST_LOST_M.max(LOST_IN_A_RIGHT_ANGLE * of)
            || part_at_once(&before[..both], &after[..both])
        {
            return true;
        }
        let steps = ((end - start) / COMPARE_M).max(0.0) as usize;
        let crossed: Vec<Point> = (0..=steps)
            .map(|k| self.at(start + k as f64 * COMPARE_M))
            .chain(after)
            .collect();
        halfway.iter().any(|a| {
            crossed
                .iter()
                .all(|b| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) > MOST_STRAY_M.powi(2))
        })
    }
}

/// Whether two lines, sampled every `COMPARE_M`, lead apart within `AT_ONCE_M`.
fn part_at_once(one: &[Point], other: &[Point]) -> bool {
    let last = one.len().min((AT_ONCE_M / COMPARE_M).round() as usize + 1);
    let Some(last) = last.checked_sub(1) else {
        return false;
    };
    let [a, b] = [one, other].map(|line| [0, 1].map(|axis| line[last][axis] - line[0][axis]));
    let [far, other_far] = [a, b].map(|[x, y]| x.hypot(y));
    far.min(other_far) > PARTS_AT_ONCE_M
        && a[0] * b[0] + a[1] * b[1] < PARTS_AT_ONCE_COS * far * other_far
}

pub struct Bend {
    pub origins: Vec<Point>,
    from: f64,
    scale: f64,
}

impl Bend {
    /// Where a point `along` the path it bends from comes to lie along the new one.
    pub fn along_new(&self, along: f64) -> f64 {
        ((along - self.from) / self.scale.max(1e-9)).max(0.0)
    }
}

/// How far from `a` to `b` the nearest point of the segment is, at least `earliest`, and its
/// distance.
fn nearest(a: Point, b: Point, to: Point, earliest: f64) -> (f64, f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let squared = (dx * dx + dy * dy).max(1e-18);
    let t = ((to[0] - a[0]) * dx + (to[1] - a[1]) * dy) / squared;
    let t = t.clamp(earliest.min(1.0), 1.0);
    let (x, y) = (to[0] - a[0] - dx * t, to[1] - a[1] - dy * t);
    (t, (x * x + y * y).sqrt())
}

fn distances(points: &[Point]) -> Vec<f64> {
    let mut total = 0.0;
    let mut along = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        if let Some(before) = i.checked_sub(1).map(|i| points[i]) {
            total += (point[0] - before[0]).hypot(point[1] - before[1]);
        }
        along.push(total);
    }
    along
}

fn resample(received: &[[f32; 2]], curved: bool) -> Option<Vec<Point>> {
    const MIN_STEP_M: f64 = 1e-3;
    let apart = |a: Point, b: Point, least: f64| (a[0] - b[0]).hypot(a[1] - b[1]) >= least;
    let on_field = |[x, y]: Point| {
        (-OFF_FIELD_M..=FIELD_LENGTH_M + OFF_FIELD_M).contains(&x)
            && (-OFF_FIELD_M..=FIELD_WIDTH_M + OFF_FIELD_M).contains(&y)
    };
    let mut plausible: Vec<Point> = Vec::with_capacity(received.len());
    for point in received.iter().map(|point| point.map(f64::from)) {
        if !point.iter().all(|c| c.is_finite()) {
            continue;
        }
        let leaps = curved
            && plausible
                .last()
                .is_some_and(|&last| apart(last, point, MOST_STEP_M));
        if !on_field(point) || leaps {
            break;
        }
        plausible.push(point);
    }
    let mut points: Vec<Point> = Vec::with_capacity(plausible.len());
    for &point in &plausible {
        if points
            .last()
            .is_none_or(|&last| apart(point, last, STILL_M))
        {
            points.push(point);
        }
    }
    // A robot that only jitters in place still has a path, so that it fades out as a stub
    // rather than going and coming back with every update. One that comes to a stop does so where
    // the last point is.
    if let Some(&last) = plausible.last() {
        match points[..] {
            [first] if apart(first, last, MIN_STEP_M) => points.push(last),
            [_, .., ref mut end] => *end = last,
            _ => {}
        }
    }
    if curved && points.len() > 2 {
        points = spline(&points);
    }
    let along = distances(&points);
    let length = along.last()?.min(MAX_LENGTH_M);
    if length < STEP_M {
        return None;
    }
    let steps = (length / STEP_M).round() as usize;
    let mut segment = 0;
    Some(
        (0..=steps)
            .map(|i| {
                let at = length * i as f64 / steps as f64;
                while segment + 2 < points.len() && along[segment + 1] < at {
                    segment += 1;
                }
                let (a, b) = (points[segment], points[segment + 1]);
                let t = (at - along[segment]) / (along[segment + 1] - along[segment]);
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            })
            .collect(),
    )
}

/// A centripetal Catmull-Rom spline through at least two points, as far as the longest line.
fn spline(points: &[Point]) -> Vec<Point> {
    let last = points.len() - 1;
    let beyond = |end: Point, inside: Point| [0, 1].map(|i| 2.0 * end[i] - inside[i]);
    let point = |i: isize| match i {
        -1 => beyond(points[0], points[1]),
        i if i as usize > last => beyond(points[last], points[last - 1]),
        i => points[i as usize],
    };
    let mut curve = Vec::with_capacity(points.len());
    let mut total = 0.0;
    for i in 0..last as isize {
        if total > MAX_LENGTH_M {
            break;
        }
        let p = [point(i - 1), point(i), point(i + 1), point(i + 2)];
        let length = (p[2][0] - p[1][0]).hypot(p[2][1] - p[1][1]);
        total += length;
        let pieces = (length.min(MAX_LENGTH_M) / STEP_M).ceil().max(1.0) as usize;
        curve.push(p[1]);
        if pieces == 1 {
            continue;
        }
        let mut t = [0.0; 4];
        for k in 1..4 {
            let step = (p[k][0] - p[k - 1][0]).hypot(p[k][1] - p[k - 1][1]);
            t[k] = t[k - 1] + step.max(1e-6).sqrt();
        }
        for piece in 1..pieces {
            let u = t[1] + (t[2] - t[1]) * piece as f64 / pieces as f64;
            let mix = |a: Point, b: Point, ta: f64, tb: f64| {
                [0, 1].map(|i| ((tb - u) * a[i] + (u - ta) * b[i]) / (tb - ta))
            };
            let a = [0, 1, 2].map(|k| mix(p[k], p[k + 1], t[k], t[k + 1]));
            let b = [0, 1].map(|k| mix(a[k], a[k + 1], t[k], t[k + 2]));
            curve.push(mix(b[0], b[1], t[1], t[2]));
        }
    }
    curve.push(points[last]);
    curve
}

/// A Gaussian along the line. Past its ends the line goes on as its own point reflection, which
/// keeps the ends where they are.
fn smooth(points: &[Point]) -> Vec<Point> {
    let reach = (3.0 * SMOOTHING_M / STEP_M) as isize;
    let weights: Vec<f64> = (-reach..=reach)
        .map(|k| (-0.5 * (k as f64 * STEP_M / SMOOTHING_M).powi(2)).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    let last = points.len() as isize - 1;
    let reflected = |end: isize, inside: isize, axis: usize| {
        let inside = points[inside.clamp(0, last) as usize];
        2.0 * points[end as usize][axis] - inside[axis]
    };
    (0..=last)
        .map(|i| {
            [0, 1].map(|axis| {
                let sum: f64 = weights
                    .iter()
                    .zip(i - reach..)
                    .map(|(weight, j)| {
                        weight
                            * if j < 0 {
                                reflected(0, -j, axis)
                            } else if j > last {
                                reflected(last, 2 * last - j, axis)
                            } else {
                                points[j as usize][axis]
                            }
                    })
                    .sum();
                sum / total
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF_WIDTH: f64 = 0.35;

    fn line(points: &[[f32; 2]]) -> Centerline {
        Centerline::new(points).unwrap()
    }

    /// 1 / radius at each point, positive where the path turns left.
    fn curvature(path: &Centerline) -> Vec<f64> {
        let last = path.points.len() - 1;
        (0..=last)
            .map(|i| {
                let (i, j) = (i.saturating_sub(1), (i + 1).min(last));
                let (a, b) = (path.left[i], path.left[j]);
                let turn = (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
                turn / (path.along[j] - path.along[i]).max(1e-9)
            })
            .collect()
    }

    fn robot(x: f64, y: f64, heading: f64) -> Pose {
        Pose { x, y, heading }
    }

    #[test]
    fn follows_the_robot_forward_only() {
        let path = line(&[[0.0, 0.0], [4.0, 0.0]]);
        let travelled = path.follow(1.2, robot(1.5, 0.2, 0.0));
        assert!((travelled - 1.5).abs() < 1e-6);
        assert!((path.follow(travelled, robot(0.5, 0.0, 0.0)) - 1.5).abs() < 1e-6);
        assert!((path.follow(travelled, robot(3.0, 2.0, 0.0)) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn finds_a_robot_that_is_already_under_way() {
        let path = line(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]]);
        let travelled = path.find(robot(4.0, 3.0, 0.0));
        assert!((path.length() - travelled - 1.0).abs() < 1e-6);
        assert_eq!(path.find(robot(0.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn a_crossing_ahead_is_not_a_shortcut() {
        let path = line(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 4.0], [2.0, -2.0]]);
        let travelled = path.follow(0.0, robot(1.8, 0.0, 0.0));
        let travelled = path.follow(travelled, robot(2.0, 0.1, 0.0));
        assert!((travelled - 2.0).abs() < 1e-6, "{travelled}");
    }

    #[test]
    fn degenerate_paths_are_no_line() {
        for points in [
            &[][..],
            &[[1.0, 1.0]],
            &[[1.0, 1.0], [1.0, 1.0]],
            &[[1.0, 1.0], [f32::NAN, 1.0]],
        ] {
            assert!(Centerline::new(points).is_none());
            assert!(Centerline::new_curved(points).is_none());
        }
        let snake: Vec<[f32; 2]> = (0..40)
            .map(|i| [if i % 2 == 0 { 1.0 } else { 15.0 }, 1.0 + i as f32 * 0.1])
            .collect();
        assert!(line(&snake).length() <= MAX_LENGTH_M + 1e-6);
    }

    #[test]
    fn a_garbled_prediction_ends_where_it_leaves_the_field_or_leaps() {
        let garbled = [
            [5.71, 4.0],
            [5.8, 4.0],
            [6.1, 3.9],
            [-5.8e26, 0.0],
            [5.68, 4.19],
            [0.0, 472.5],
        ];
        let path = Centerline::new_curved(&garbled).unwrap();
        assert!(path.length() < 0.5, "{}", path.length());
        assert!(Centerline::new_curved(&[[0.0, 156.9], [0.0, 0.0], [5.0, 4.0]]).is_none());
        let leap = Centerline::new_curved(&[[1.0, 1.0], [1.5, 1.0], [2.0, 1.0], [9.0, 1.0]]);
        assert!((leap.unwrap().length() - 1.0).abs() < 0.05);
        let across = Centerline::new(&[[1.0, 1.0], [15.0, 7.0]]).unwrap();
        assert!(across.length() > 15.0);
    }

    #[test]
    fn ends_stay_put_and_corners_are_rounded() {
        let path = line(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]);
        let last = path.points[path.points.len() - 1];
        assert!((path.points[0][0].hypot(path.points[0][1])) < 1e-9);
        assert!((last[0] - 2.0).hypot(last[1] - 2.0) < 1e-9);
        let curvature = curvature(&path);
        let tightest = curvature.iter().fold(0.0f64, |a, &b| a.max(b));
        assert!((2.0..8.0).contains(&tightest), "{tightest}");
        assert!(curvature.iter().all(|&c| c > -1e-3));
    }

    #[test]
    fn the_ribbon_starts_under_the_bumper_and_moves_with_the_robot() {
        let path = line(&[[0.0, 0.0], [6.0, 0.0]]);
        let mut before = None;
        for i in 0..400 {
            let x = f64::from(i) * 0.01;
            let pose = robot(x, 0.0, 0.0);
            let start = path.starts_at(path.follow(0.0, pose), pose, HALF_WIDTH);
            assert!((start - (x + ROBOT_HALF_M - TUCK_M)).abs() < 1e-6);
            if let Some(before) = before.replace(start) {
                assert!((start - before - 0.01).abs() < 1e-6);
            }
        }
        assert_eq!(
            path.starts_at(5.9, robot(5.9, 0.0, 0.0), HALF_WIDTH),
            path.length()
        );
    }

    fn corners_outside(path: &Centerline, start: f64, robot: Pose) -> f64 {
        let (middle, left) = (path.at(start), path.left_at(start));
        [-HALF_WIDTH, HALF_WIDTH]
            .map(|aside| [0, 1].map(|axis| middle[axis] + left[axis] * aside))
            .map(|corner| robot.distance_to(corner))
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max)
    }

    #[test]
    fn the_cut_is_under_the_robot_however_it_is_turned() {
        let straight = line(&[[0.0, 0.0], [6.0, 0.0]]);
        let bent = line(&[[0.0, 0.0], [2.0, 0.0], [2.5, 0.5], [2.5, 4.0]]);
        for path in [straight, bent] {
            for turn in 0..360 {
                let along = 1.0 + f64::from(turn) * 0.005;
                let [x, y] = path.at(along);
                let pose = robot(x, y, f64::from(turn).to_radians());
                let start = path.starts_at(along, pose, HALF_WIDTH);
                let outside = corners_outside(&path, start, pose);
                assert!(outside < -0.04, "{turn} {start} {outside}");
                assert!(start > along - 0.2, "{turn} {along} {start}");
            }
        }
    }

    #[test]
    fn the_cut_glides_while_the_robot_spins_beside_its_path() {
        let path = line(&[[0.0, 0.0], [6.0, 0.0]]);
        for aside in [0.0, 0.05, 0.1, 0.2, 0.3] {
            let mut before: Option<f64> = None;
            for i in 0..720 {
                let pose = robot(2.0, aside, (f64::from(i) * 0.5).to_radians());
                let start = path.starts_at(2.0, pose, HALF_WIDTH);
                if let Some(before) = before.replace(start) {
                    assert!((start - before).abs() < 0.03, "{aside} {i}");
                }
                assert!(robot(2.0, aside, pose.heading).distance_to(path.at(start)) < 0.0);
            }
        }
    }

    #[test]
    fn the_robot_covers_the_part_of_the_cut_that_is_under_it() {
        let half = ROBOT_HALF_M - SIDE_TUCK_M;
        let covers = |x: f64, y: f64, heading: f64| {
            robot(x, y, heading).covers([0.0, 0.0], [0.0, 1.0], [-0.35, 0.35])
        };
        assert_eq!(covers(0.1, 0.0, 0.0), [-0.35, 0.35]);
        let [low, high] = covers(0.0, 0.2, 0.0);
        assert!((low - (0.2 - half)).abs() < 1e-9 && high == 0.35);
        let [low, high] = covers(half, 0.0, std::f64::consts::FRAC_PI_4);
        let reach = half * (2f64.sqrt() - 1.0);
        assert!((low + reach).abs() < 1e-9 && (high - reach).abs() < 1e-9);
        assert_eq!(covers(0.0, 1.0, 0.0), [0.35, 0.35]);
    }

    #[test]
    fn far_apart_points_make_a_smooth_curve_through_them() {
        let path =
            Centerline::new_curved(&[[0.0, 0.0], [0.8, 0.0], [1.4, 0.5], [1.6, 1.3]]).unwrap();
        for through in [[0.8, 0.0], [1.4, 0.5]] {
            let nearest = path
                .points
                .iter()
                .map(|p| (p[0] - through[0]).hypot(p[1] - through[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(nearest < 0.03, "{through:?} {nearest}");
        }
        for pair in curvature(&path).windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.2, "{pair:?}");
        }
    }

    #[test]
    fn a_replan_bends_from_where_it_starts_on_the_old_path_to_its_end() {
        let old = line(&[[0.0, 0.0], [5.0, 0.0]]);
        let new = line(&[[1.0, 0.1], [3.0, 2.0]]);
        let origins = old.bend_into(&new, 0.9, old.length(), 0.5).unwrap().origins;
        let first = origins[0];
        let last = origins[origins.len() - 1];
        assert!(
            (first[0] - 1.0).abs() < 0.02 && first[1].abs() < 1e-9,
            "{first:?}"
        );
        assert!((last[0] - 5.0).abs() < 1e-6, "{last:?}");
        assert!(origins.iter().all(|o| o[1].abs() < 1e-9));
        let shorter = old.bend_into(&new, 0.9, 3.0, 0.5).unwrap().origins;
        assert!((shorter[shorter.len() - 1][0] - 3.0).abs() < 1e-6);
        let elsewhere = line(&[[2.0, 1.0], [4.0, 3.0]]);
        assert!(old.bend_into(&elsewhere, 0.0, old.length(), 0.5).is_none());
        assert!(old.bend_into(&elsewhere, 0.0, old.length(), 1.5).is_some());
    }

    #[test]
    fn a_path_sweeps_into_one_it_reaches_only_over_other_ground() {
        let old = line(&[[2.0, 2.0], [4.0, 2.0], [6.0, 2.0]]);
        for (points, sweeps) in [
            (vec![[2.0, 2.0], [4.0, 2.2], [6.0, 2.7]], false),
            (vec![[2.0, 2.0], [3.0, 2.0]], false),
            (vec![[2.0, 2.0], [6.0, 2.0], [6.0, 5.0]], false),
            (vec![[2.0, 2.0], [4.0, 2.0], [5.5, 4.0]], true),
            (vec![[2.0, 2.0], [2.0, 6.0]], true),
            (vec![[2.0, 2.0], [0.0, 2.0]], true),
            (vec![[2.0, 2.0], [2.5, 2.0], [0.5, 2.05]], true),
            (vec![[2.0, 2.0], [4.0, 2.0], [-1.5, 2.05]], true),
            (vec![[2.0, 2.0], [5.4, 2.0], [-1.5, 2.05]], false),
        ] {
            let new = line(&points);
            let bend = old.bend_into(&new, 0.0, old.length(), 1.5).unwrap();
            let swept = old.sweeps(&new, &bend, [0.0, old.length()]);
            assert_eq!(swept, sweeps, "{points:?}");
        }
    }

    #[test]
    fn a_path_of_any_length_sweeps_into_one_that_turns_it_by_a_right_angle_or_more() {
        let toward = |length: f64, turn: f64| {
            let (sin, cos) = turn.to_radians().sin_cos();
            line(
                &[[8.0, 4.0], [8.0 + length * cos, 4.0 + length * sin]]
                    .map(|p| p.map(|v| v as f32)),
            )
        };
        for was in [0.5, 0.7, 1.0, 1.5, 2.3, 4.0] {
            for will_be in [0.5, 0.7, 1.0, 1.5, 2.3, 4.0, 6.0] {
                for (turn, sweeps) in [(10.0, false), (90.0, true), (135.0, true), (180.0, true)] {
                    let (old, new) = (toward(was, 0.0), toward(will_be, turn));
                    let bend = old.bend_into(&new, 0.0, old.length(), 1.5).unwrap();
                    let swept = old.sweeps(&new, &bend, [0.0, old.length()]);
                    assert_eq!(swept, sweeps, "{was} to {will_be} by {turn}");
                }
            }
        }
    }
}
