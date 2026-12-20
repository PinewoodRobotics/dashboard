//! The middle of the ribbon that shows the planned path, as field coordinates: evenly sampled and
//! rounded off, so that a wide ribbon can follow it through sharp corners.

const STEP_M: f64 = 0.02;
const SMOOTHING_M: f64 = 0.18;
/// Longer than any drive across the field; a garbled path must not exhaust memory.
const MAX_LENGTH_M: f64 = 100.0;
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
/// Two paths at most this far apart are one path that was corrected.
const SAME_PATH_M: f64 = 0.15;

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
    /// 1 / radius, positive where the path turns left.
    pub curvature: Vec<f64>,
}

pub struct Correction {
    /// Meters to the left of each point where the old path ran.
    pub left: Vec<f64>,
    /// How much farther the new path goes.
    pub longer_by: f64,
}

impl Centerline {
    pub fn new(points: &[[f32; 2]]) -> Option<Self> {
        let received = resample(points)?;
        let points = smooth(&received);
        let along = distances(&points);
        let last = points.len() - 1;
        let left: Vec<Point> = (0..=last)
            .map(|i| {
                let (a, b) = (points[i.saturating_sub(1)], points[(i + 1).min(last)]);
                let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-12);
                [-(b[1] - a[1]) / length, (b[0] - a[0]) / length]
            })
            .collect();
        let curvature = (0..=last)
            .map(|i| {
                let (i, j) = (i.saturating_sub(1), (i + 1).min(last));
                let (a, b) = (left[i], left[j]);
                let turn = (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
                turn / (along[j] - along[i]).max(1e-9)
            })
            .collect();
        Some(Self {
            points,
            along,
            left,
            curvature,
        })
    }

    pub fn length(&self) -> f64 {
        self.along[self.along.len() - 1]
    }

    pub fn at(&self, along: f64) -> Point {
        self.between(&self.points, along)
    }

    pub fn left_at(&self, along: f64) -> Point {
        self.between(&self.left, along)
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
        const FREE_SKIP_M: f64 = 0.5;
        let mut best = (f64::INFINITY, f64::INFINITY, travelled);
        for (ends, along) in self.points.windows(2).zip(self.along.windows(2)) {
            if along[1] < travelled {
                continue;
            }
            let earliest = (travelled - along[0]).max(0.0) / (along[1] - along[0]);
            let (t, distance) = nearest(ends[0], ends[1], [robot.x, robot.y], earliest);
            let at = along[0] + (along[1] - along[0]) * t;
            let cost = distance + skip_cost * (at - travelled - FREE_SKIP_M).max(0.0);
            if cost < best.0 {
                best = (cost, distance, at);
            }
        }
        if best.1 < ON_PATH_M {
            best.2
        } else {
            travelled
        }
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

    /// What became of `old`, drawn up to `old_end` along it, if this path only corrects it.
    pub fn correction_of(&self, old: &[Point], old_end: f64) -> Option<Correction> {
        const WINDOW: usize = 25;
        let old_along = distances(old);
        let last = old.len().checked_sub(2)?;
        let near = |point: Point, range: std::ops::RangeInclusive<usize>| {
            range
                .map(|i| {
                    let (t, distance) = nearest(old[i], old[i + 1], point, 0.0);
                    (distance, i, t)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let mut segment = near(self.points[0], 0..=last)?.1;
        let mut left = Vec::with_capacity(self.points.len());
        let mut longer_by = None;
        let mut reached = 0.0;
        for (i, &point) in self.points.iter().enumerate() {
            let window = segment.saturating_sub(2)..=(segment + WINDOW).min(last);
            let (distance, at, t) = near(point, window)?;
            if at == last && t >= 1.0 {
                longer_by.get_or_insert(self.length() - self.along[i]);
                left.push(left.last().copied().unwrap_or(0.0));
                continue;
            }
            if distance > SAME_PATH_M {
                return None;
            }
            segment = at;
            reached = old_along[at] + (old_along[at + 1] - old_along[at]) * t;
            let (a, b, normal) = (old[at], old[at + 1], self.left[i]);
            let there = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            left.push((there[0] - point[0]) * normal[0] + (there[1] - point[1]) * normal[1]);
        }
        let shorter_by = old_end - reached;
        match longer_by {
            Some(longer_by) => Some(Correction {
                left,
                longer_by: longer_by + (old_along[last + 1] - old_end).max(0.0),
            }),
            None => (shorter_by <= SAME_PATH_M).then_some(Correction {
                left,
                longer_by: (-shorter_by).max(0.0),
            }),
        }
    }
}

/// How far from `a` to `b` the nearest point of the segment is, at least `earliest`, and its
/// distance.
fn nearest(a: Point, b: Point, to: Point, earliest: f64) -> (f64, f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let squared = (dx * dx + dy * dy).max(1e-18);
    let t = ((to[0] - a[0]) * dx + (to[1] - a[1]) * dy) / squared;
    let t = t.clamp(earliest.min(1.0), 1.0);
    (t, (to[0] - a[0] - dx * t).hypot(to[1] - a[1] - dy * t))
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

fn resample(received: &[[f32; 2]]) -> Option<Vec<Point>> {
    const MIN_STEP_M: f64 = 1e-3;
    let mut points: Vec<Point> = Vec::with_capacity(received.len());
    for point in received.iter().map(|point| point.map(f64::from)) {
        let distinct = points.last().is_none_or(|last: &Point| {
            (point[0] - last[0]).hypot(point[1] - last[1]) >= MIN_STEP_M
        });
        if point.iter().all(|c| c.is_finite()) && distinct {
            points.push(point);
        }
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
        }
        assert!(line(&[[0.0, 0.0], [1e9, 0.0]]).length() <= MAX_LENGTH_M + 1e-6);
    }

    #[test]
    fn ends_stay_put_and_corners_are_rounded() {
        let path = line(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]);
        let last = path.points[path.points.len() - 1];
        assert!((path.points[0][0].hypot(path.points[0][1])) < 1e-9);
        assert!((last[0] - 2.0).hypot(last[1] - 2.0) < 1e-9);
        let tightest = path.curvature.iter().fold(0.0f64, |a, &b| a.max(b));
        assert!((2.0..8.0).contains(&tightest), "{tightest}");
        assert!(path.curvature.iter().all(|&c| c > -1e-3));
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
    fn a_small_correction_is_told_from_a_new_path() {
        let old = line(&[[0.0, 0.0], [5.0, 0.0]]);
        let aside = line(&[[1.0, 0.1], [5.0, 0.1]]);
        let correction = aside.correction_of(&old.points, old.length()).unwrap();
        assert!(
            correction
                .left
                .iter()
                .all(|&left| (left + 0.1).abs() < 1e-6)
        );
        assert!(correction.longer_by < 1e-6);

        let longer = line(&[[1.0, 0.05], [7.0, 0.05]]);
        let correction = longer.correction_of(&old.points, old.length()).unwrap();
        assert!(
            (correction.longer_by - 2.0).abs() < 0.05,
            "{}",
            correction.longer_by
        );

        for other in [
            [[0.0, 0.3], [5.0, 0.3]],
            [[0.0, 0.0], [5.0, 1.0]],
            [[0.0, 0.0], [4.0, 0.0]],
        ] {
            assert!(
                line(&other)
                    .correction_of(&old.points, old.length())
                    .is_none()
            );
        }
    }
}
