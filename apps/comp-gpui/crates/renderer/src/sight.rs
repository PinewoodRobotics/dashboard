//! What of the field may stand between the camera and the robot. As long as the robot is in view
//! nothing changes. Once a structure hides it, the structure clears where it covers the robot,
//! fragment by fragment, in `field.wesl`, whose `clearing` is the same as the one here. One that
//! the robot is under or close to never clears: where it hides the robot it draws the robot's
//! outline over itself. A structure that hides the robot fades as a whole only right before the
//! camera is in it. A trench never does any of this but draw the outline.

use bevy::math::{Quat, Vec2, Vec3};

/// The camera swings through structures faster than they could fade once they block the view, so
/// they go with its distance, between these two.
const GONE_AT_M: f32 = 0.15;
const WHOLE_AT_M: f32 = 0.5;
/// Closer than this to the robot, a structure does not clear for it, and from this much farther it
/// clears fully. The robot's own reach is added to both.
const NEAR_M: f32 = 0.3;
const CLEAR_WITHIN_M: f32 = 0.4;
/// The shares of the robot that have to be hidden for a structure to start to clear or fade, and
/// to do so fully.
const HIDDEN: (f32, f32) = (0.25, 0.6);
/// The share that has to be hidden for the outline to show fully.
const OUTLINED_AT: f32 = 0.15;
/// How deep a line of sight has to pass inside a block to start to count as blocked, and to count
/// fully, at most, and as shares of half the block's thickness. Corners of the CAD are cut off.
const DEEP_M: (f32, f32) = (0.1, 0.25);
const DEEP_SHARE: (f32, f32) = (0.3, 0.8);
const SAMPLES: usize = 5;
/// Surfaces this near the camera give way to it, as `field.wesl` has it.
const DISSOLVED_BEFORE_M: f32 = 0.25;
/// How far around the robot's box a structure still clears, fading out over that.
#[cfg(test)]
pub const EDGE_M: f32 = 0.15;
/// How far in front of the robot a surface has to stand to start clearing, and over how much more
/// it clears completely.
#[cfg(test)]
pub const CLEAR_FROM_M: f32 = 0.1;
#[cfg(test)]
pub const CLEAR_OVER_M: f32 = 0.5;
#[cfg(test)]
pub const CLOSEST_STEPS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub low: Vec3,
    pub high: Vec3,
}

impl Block {
    fn distance(&self, point: Vec3) -> f32 {
        point.distance(point.clamp(self.low, self.high))
    }

    /// Whether the line passes this deep inside.
    pub fn holds(&self, from: Vec3, to: Vec3, deep: f32) -> bool {
        let low = self.low + deep;
        let high = self.high - deep;
        let way = to - from;
        let (mut enter, mut leave) = (0.0f32, 1.0f32);
        for axis in 0..3 {
            if way[axis].abs() < 1e-9 {
                if from[axis] < low[axis] || from[axis] > high[axis] {
                    return false;
                }
                continue;
            }
            let a = (low[axis] - from[axis]) / way[axis];
            let b = (high[axis] - from[axis]) / way[axis];
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        enter <= leave
    }

    /// From 0 to 1. It goes by how deep the line passes inside, so that it comes in gradually.
    fn blocks(&self, from: Vec3, to: Vec3) -> f32 {
        let thickness = ((self.high - self.low) / 2.0).min_element();
        let starts = DEEP_M.0.min(DEEP_SHARE.0 * thickness);
        let full = DEEP_M.1.min(DEEP_SHARE.1 * thickness);
        if !self.holds(from, to, starts) {
            return 0.0;
        }
        let (mut deep, mut beyond) = (starts, full);
        for _ in 0..8 {
            let middle = (deep + beyond) / 2.0;
            if self.holds(from, to, middle) {
                deep = middle;
            } else {
                beyond = middle;
            }
        }
        smoothstep(starts, full, beyond)
    }
}

pub struct Obstacle {
    pub bounds: Block,
    /// The parts that can hide a robot, unlike poles and signs.
    pub bodies: Vec<Block>,
    pub stays_whole: bool,
}

impl Obstacle {
    fn distance(&self, point: Vec3) -> f32 {
        let distances = self.bodies.iter().map(|body| body.distance(point));
        distances.fold(f32::INFINITY, f32::min)
    }

    /// The share of the robot that is hidden from `eye`.
    fn hides(&self, eye: Vec3, robot: &RobotBox) -> f32 {
        let turn = Quat::from_rotation_y(robot.yaw);
        let at = |step: usize| 2.0 * step as f32 / (SAMPLES - 1) as f32 - 1.0;
        let mut hidden = 0.0;
        for x in 0..SAMPLES {
            for z in 0..SAMPLES {
                let aside = Vec3::new(at(x), 0.0, at(z)) * robot.half;
                let place = robot.middle + turn * aside;
                let blocks = self.bodies.iter().map(|body| body.blocks(eye, place));
                hidden += blocks.fold(0.0, f32::max);
            }
        }
        hidden / (SAMPLES * SAMPLES) as f32
    }
}

/// The box the robot stands in, turned about the vertical by `yaw` as the robot is in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RobotBox {
    pub middle: Vec3,
    pub half: Vec3,
    pub yaw: f32,
}

impl RobotBox {
    #[cfg(test)]
    fn to_local(&self, v: Vec3) -> Vec3 {
        let (sin, cos) = self.yaw.sin_cos();
        Vec3::new(cos * v.x - sin * v.z, v.y, sin * v.x + cos * v.z)
    }

    /// Of a sphere around everything that may clear for it.
    #[cfg(test)]
    fn reach(&self) -> f32 {
        self.half.length() + EDGE_M
    }
}

pub struct Sight {
    pub eye: Vec3,
    pub robot: RobotBox,
}

#[derive(Debug, PartialEq)]
pub struct Presence {
    pub opacity: f32,
    /// How much the mark it leaves on the carpet shows.
    pub footprint: f32,
    /// How much it clears where it covers the robot.
    pub clear: f32,
    /// How much of the robot's outline it shows where it covers the robot.
    pub outlined: f32,
    /// Whether the camera is so close that some of its surfaces give way.
    pub is_close: bool,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            footprint: 0.0,
            clear: 0.0,
            outlined: 0.0,
            is_close: false,
        }
    }
}

impl Presence {
    /// Each is a function of where the camera and the robot are, with no state carried over, so
    /// nothing pops as the camera moves.
    pub fn new(obstacle: &Obstacle, sight: &Sight) -> Self {
        let Sight { eye, robot } = sight;
        let share = obstacle.hides(*eye, robot);
        let outlined = smoothstep(0.0, OUTLINED_AT, share);
        if obstacle.stays_whole {
            return Self {
                outlined,
                ..Self::default()
            };
        }
        let hidden = smoothstep(HIDDEN.0, HIDDEN.1, share);
        let gone = 1.0 - smoothstep(GONE_AT_M, WHOLE_AT_M, obstacle.distance(*eye));
        let away = obstacle.distance(robot.middle) - robot.half.length() - NEAR_M;
        Self {
            opacity: 1.0 - gone * hidden,
            footprint: gone * hidden,
            clear: smoothstep(0.0, CLEAR_WITHIN_M, away) * hidden,
            outlined,
            is_close: obstacle.bounds.distance(*eye) < DISSOLVED_BEFORE_M,
        }
    }

    /// Whether some of it may have to be drawn translucent while the rest is solid.
    pub fn is_in_parts(&self) -> bool {
        self.clear > 0.0 || self.is_close
    }
}

/// The robot's bumper outline, which the field draws over itself where it hides it (`outline` in
/// `field.wesl`): a rounded rectangle at the top of the bumper, with a faint fill inside and on
/// low walls up from it that fade out upward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub middle: Vec3,
    /// From the outline's own frame, in which it lies flat at y = 0, to the world.
    pub rotation: Quat,
    pub half: Vec2,
    pub opacity: f32,
}

#[cfg(test)]
pub const OUTLINE_CORNER_M: f32 = 0.06;
/// How far in front of the outline a surface has to stand to show it at all, and over how much
/// more it comes in fully, which keeps it off the surfaces the robot touches or reaches into.
#[cfg(test)]
pub const OUTLINE_BEFORE_M: f32 = 0.1;
#[cfg(test)]
pub const OUTLINE_OVER_M: f32 = 0.3;
#[cfg(test)]
pub const OUTLINE_WALL_M: f32 = 0.3;
#[cfg(test)]
pub const OUTLINE_LINE: f32 = 0.9;
#[cfg(test)]
pub const OUTLINE_FILL: f32 = 0.06;
#[cfg(test)]
pub const OUTLINE_LINE_PX: f32 = 0.8;
/// A surface shows the outline only as far as it hides what is behind it: from not at all at
/// the first opacity to fully at the second.
#[cfg(test)]
pub const OUTLINE_HIDDEN: (f32, f32) = (0.3, 0.65);

#[cfg(test)]
fn rounded_rect(p: Vec2, half: Vec2) -> f32 {
    let q = p.abs() - half + OUTLINE_CORNER_M;
    q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - OUTLINE_CORNER_M
}

#[cfg(test)]
fn joined(span: Vec2, other: Vec2) -> Vec2 {
    if other.x > other.y {
        span
    } else {
        Vec2::new(span.x.min(other.x), span.y.max(other.y))
    }
}

#[cfg(test)]
fn rounded_span(from: Vec2, way: Vec2, half: Vec2) -> Vec2 {
    let box_span = |half: Vec2| {
        let way = way.map(|c| if c.abs() < 1e-6 { 1e-6 } else { c });
        let (a, b) = ((-half - from) / way, (half - from) / way);
        Vec2::new(a.min(b).max_element(), a.max(b).min_element())
    };
    let circle_span = |middle: Vec2| {
        let f = from - middle;
        let a = way.dot(way).max(1e-12);
        let b = f.dot(way);
        let d = b * b - a * (f.dot(f) - OUTLINE_CORNER_M * OUTLINE_CORNER_M);
        if d < 0.0 {
            return Vec2::new(1e9, -1e9);
        }
        Vec2::new(-b - d.sqrt(), -b + d.sqrt()) / a
    };
    let inner = half - OUTLINE_CORNER_M;
    let mut span = Vec2::new(1e9, -1e9);
    span = joined(span, box_span(Vec2::new(half.x, inner.y)));
    span = joined(span, box_span(Vec2::new(inner.x, half.y)));
    for corner in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        span = joined(span, circle_span(inner * Vec2::from(corner)));
    }
    span
}

/// How much of the outline a surface at `point` shows, before its own opacity, where a pixel
/// covers `pixel_m` of the outline's plane.
#[cfg(test)]
pub fn outline(eye: Vec3, point: Vec3, outline: &Outline, pixel_m: f32) -> f32 {
    let inverse = outline.rotation.inverse();
    let from = inverse * (eye - outline.middle);
    let way = inverse * (point - eye);
    let in_front = |at: f32| {
        let before = (at - 1.0) * way.length();
        smoothstep(OUTLINE_BEFORE_M, OUTLINE_BEFORE_M + OUTLINE_OVER_M, before)
    };
    let on_plane_at = -from.y / if way.y.abs() < 1e-6 { 1e-6 } else { way.y };
    let on_plane = Vec2::new(from.x, from.z) + Vec2::new(way.x, way.z) * on_plane_at;
    let edge = rounded_rect(on_plane, outline.half);
    let px = OUTLINE_LINE_PX;
    let line = in_front(on_plane_at) * (1.0 - smoothstep(px - 0.5, px + 0.5, edge.abs() / pixel_m));
    let mut fill = in_front(on_plane_at) * (1.0 - smoothstep(-pixel_m, pixel_m, edge));
    let span = rounded_span(
        Vec2::new(from.x, from.z),
        Vec2::new(way.x, way.z),
        outline.half,
    );
    for at in [span.x, span.y] {
        let up = (from.y + way.y * at) / OUTLINE_WALL_M;
        if span.x <= span.y && (0.0..=1.0).contains(&up) {
            fill = fill.max(in_front(at) * (1.0 - up) * (1.0 - up));
        }
    }
    (OUTLINE_LINE * line).max(OUTLINE_FILL * fill) * outline.opacity
}

#[cfg(test)]
pub fn hides(opacity: f32) -> f32 {
    smoothstep(OUTLINE_HIDDEN.0, OUTLINE_HIDDEN.1, opacity)
}

#[cfg(test)]
fn distance_to_box(p: Vec3, half: Vec3) -> f32 {
    let q = p.abs() - half;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

/// How much of a surface at `point` clears away to show the robot behind it, from 0 to 1.
#[cfg(test)]
pub fn clearing(eye: Vec3, point: Vec3, robot: &RobotBox) -> f32 {
    let to_point = point - eye;
    let point_at = to_point.length();
    let way = robot
        .to_local(to_point / point_at)
        .map(|c| if c.abs() < 1e-6 { 1e-6 } else { c });
    let from = robot.to_local(eye - robot.middle);
    let grown = robot.half + EDGE_M;
    let inverse = way.recip();
    let a = (-grown - from) * inverse;
    let b = (grown - from) * inverse;
    let enter = a.min(b).max_element().max(0.0);
    let leave = a.max(b).min_element();
    if enter > leave {
        return 0.0;
    }
    let mut span = bevy::math::Vec2::new(enter, leave);
    for _ in 0..CLOSEST_STEPS {
        let third = (span.y - span.x) / 3.0;
        let near = distance_to_box(from + way * (span.x + third), robot.half);
        let far = distance_to_box(from + way * (span.y - third), robot.half);
        if near < far {
            span.y -= third;
        } else {
            span.x += third;
        }
    }
    let closest = distance_to_box(from + way * (0.5 * (span.x + span.y)), robot.half);
    let beside = 1.0 - smoothstep(0.0, EDGE_M, closest);
    let in_front = smoothstep(CLEAR_FROM_M, CLEAR_FROM_M + CLEAR_OVER_M, enter - point_at);
    beside * in_front
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB_LOW: Vec3 = Vec3::new(-0.6, 0.0, -0.6);
    const HUB_HIGH: Vec3 = Vec3::new(0.6, 1.8, 0.6);

    fn obstacle(low: Vec3, high: Vec3, bodies: Vec<Block>, stays_whole: bool) -> Obstacle {
        Obstacle {
            bounds: Block { low, high },
            bodies,
            stays_whole,
        }
    }

    fn hub() -> Obstacle {
        let body = Block {
            low: HUB_LOW,
            high: HUB_HIGH,
        };
        obstacle(HUB_LOW, HUB_HIGH, vec![body], false)
    }

    fn trench() -> Obstacle {
        let (low, high) = (Vec3::new(-0.6, 0.0, 2.45), Vec3::new(0.6, 0.74, 4.12));
        let beam = Block {
            low: Vec3::new(-0.2, 0.46, 2.45),
            high: Vec3::new(0.2, 0.74, 4.12),
        };
        obstacle(low, high, vec![beam], true)
    }

    fn robot_at(x: f32, z: f32, yaw: f32) -> RobotBox {
        RobotBox {
            middle: Vec3::new(x, 0.27, z),
            half: Vec3::new(0.44, 0.27, 0.44),
            yaw,
        }
    }

    /// The chase camera, 4 m behind the robot and 2.9 m up, for a robot heading toward +x or -x.
    fn chase(robot: &RobotBox, toward: f32) -> Vec3 {
        robot.middle + Vec3::new(-4.0 * toward, 2.6, 0.0)
    }

    fn surface(obstacle: &Obstacle, steps: usize) -> Vec<Vec3> {
        let Block { low, high } = obstacle.bounds;
        let size = high - low;
        let mut points = Vec::new();
        for i in 0..=steps {
            for j in 0..=steps {
                let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
                for axis in 0..3 {
                    for side in [0.0, 1.0] {
                        let mut at = Vec3::ZERO;
                        at[axis] = side;
                        at[(axis + 1) % 3] = u;
                        at[(axis + 2) % 3] = v;
                        points.push(low + at * size);
                    }
                }
            }
        }
        points
    }

    fn settled(obstacle: &Obstacle, sight: &Sight) -> Presence {
        Presence::new(obstacle, sight)
    }

    #[test]
    fn the_shader_clears_as_here() {
        let shader = include_str!("field.wesl");
        for line in [
            format!("const EDGE_M = {EDGE_M:?};"),
            format!("const DISSOLVED_BEFORE_M = {DISSOLVED_BEFORE_M:?};"),
            format!("const CLEAR_FROM_M = {CLEAR_FROM_M:?};"),
            format!("const CLEAR_OVER_M = {CLEAR_OVER_M:?};"),
            format!("const CLOSEST_STEPS = {CLOSEST_STEPS};"),
            format!("const OUTLINE_CORNER_M = {OUTLINE_CORNER_M:?};"),
            format!("const OUTLINE_BEFORE_M = {OUTLINE_BEFORE_M:?};"),
            format!("const OUTLINE_OVER_M = {OUTLINE_OVER_M:?};"),
            format!("const OUTLINE_WALL_M = {OUTLINE_WALL_M:?};"),
            format!("const OUTLINE_LINE = {OUTLINE_LINE:?};"),
            format!("const OUTLINE_FILL = {OUTLINE_FILL:?};"),
            format!("const OUTLINE_LINE_PX = {OUTLINE_LINE_PX:?};"),
            format!(
                "const OUTLINE_HIDDEN = vec2<f32>({:?}, {:?});",
                OUTLINE_HIDDEN.0, OUTLINE_HIDDEN.1
            ),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn a_hub_beyond_the_robot_stays_whole() {
        for yaw in [0.0, 0.4, -0.7] {
            let robot = robot_at(-1.25, 0.0, yaw);
            let sight = Sight {
                eye: chase(&robot, 1.0),
                robot,
            };
            assert_eq!(settled(&hub(), &sight), Presence::default());
            for point in surface(&hub(), 12) {
                assert_eq!(clearing(sight.eye, point, &robot), 0.0, "{point}");
            }
        }
    }

    #[test]
    fn a_trench_over_or_beside_the_robot_stays_whole() {
        for x in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let robot = robot_at(x, 3.2, 0.0);
            let sight = Sight {
                eye: chase(&robot, 1.0),
                robot,
            };
            let presence = settled(&trench(), &sight);
            let outlined = presence.outlined;
            assert_eq!(
                presence,
                Presence {
                    outlined,
                    ..Presence::default()
                },
                "{x}"
            );
        }
    }

    #[test]
    fn a_trench_shows_the_outline_only_while_the_robot_is_under_it() {
        for (x, outlined) in [(0.0, 1.0), (1.1, 0.0)] {
            let robot = robot_at(x, 3.2, 0.0);
            let eye = robot.middle + Vec3::new(-3.0, 2.8, 0.0);
            let presence = settled(&trench(), &Sight { eye, robot });
            assert_eq!(presence.outlined, outlined, "{x}");
        }
    }

    #[test]
    fn a_structure_before_the_robot_clears_only_where_it_covers_it() {
        let robot = robot_at(2.0, 0.0, 0.3);
        let eye = chase(&robot, 1.0);
        let sight = Sight { eye, robot };
        let presence = settled(&hub(), &sight);
        assert_eq!(presence.clear, 1.0);
        let seen_toward = |toward: Vec3| {
            let way = (toward - eye).normalize();
            let a = (HUB_LOW - eye) / way;
            let b = (HUB_HIGH - eye) / way;
            let (enter, leave) = (a.min(b).max_element(), a.max(b).min_element());
            (enter < leave).then(|| eye + way * enter)
        };
        let over_robot = seen_toward(robot.middle).expect("the hub hides the robot");
        assert_eq!(clearing(eye, over_robot, &robot), 1.0);
        let beside = seen_toward(robot.middle + Vec3::Z * 1.0).expect("the hub is beside it");
        assert_eq!(clearing(eye, beside, &robot), 0.0);
        let points = surface(&hub(), 24);
        let mut cleared = 0;
        for &point in &points {
            if clearing(eye, point, &robot) > 0.0 {
                cleared += 1;
                let way = (point - eye).normalize();
                let along = (robot.middle - eye).dot(way);
                let miss = (eye + way * along).distance(robot.middle);
                assert!(miss < robot.reach(), "{point}");
            }
        }
        assert!(cleared > 0 && cleared < points.len() / 6, "{cleared}");
    }

    #[test]
    fn a_structure_away_from_the_line_of_sight_is_left_alone() {
        let robot = robot_at(-1.1, 4.0, 0.0);
        let sight = Sight {
            eye: chase(&robot, 1.0),
            robot,
        };
        assert_eq!(settled(&hub(), &sight), Presence::default());
    }

    /// How much of each surface point shows, from a camera orbiting the robot in `steps` at the
    /// chase camera's distance and height, starting from beyond the robot as seen from -x.
    fn orbit(obstacle: &Obstacle, robot: &RobotBox, steps: usize) -> Vec<Vec<f32>> {
        let points = surface(obstacle, 16);
        (0..steps)
            .map(|step| {
                let angle = std::f32::consts::TAU * step as f32 / steps as f32;
                let (sin, cos) = angle.sin_cos();
                let eye = robot.middle + Vec3::new(4.0 * cos, 2.6, 4.0 * sin);
                let sight = Sight { eye, robot: *robot };
                let presence = settled(obstacle, &sight);
                points
                    .iter()
                    .map(|&point| {
                        let cleared = if presence.clear > 0.0 {
                            presence.clear * clearing(eye, point, robot)
                        } else {
                            0.0
                        };
                        presence.opacity * (1.0 - cleared)
                    })
                    .collect()
            })
            .collect()
    }

    fn largest_step(shown: &[Vec<f32>]) -> f32 {
        let mut largest = 0.0f32;
        for (i, now) in shown.iter().enumerate() {
            let next = &shown[(i + 1) % shown.len()];
            for (a, b) in now.iter().zip(next) {
                largest = largest.max((a - b).abs());
            }
        }
        largest
    }

    #[test]
    fn nothing_near_the_robot_changes_as_the_camera_orbits_it() {
        let beside_hub = robot_at(-1.25, 0.0, 0.3);
        let under_trench = robot_at(0.0, 3.2, 0.0);
        for (obstacle, robot) in [(hub(), beside_hub), (trench(), under_trench)] {
            let shown = orbit(&obstacle, &robot, 360);
            assert!(shown.iter().flatten().all(|&shown| shown == 1.0));
        }
    }

    #[test]
    fn a_structure_before_the_robot_clears_smoothly_as_the_camera_orbits() {
        let robot = robot_at(2.0, 0.0, 0.3);
        let shown = orbit(&hub(), &robot, 360);
        let least = shown.iter().flatten().fold(1.0f32, |a, &b| a.min(b));
        assert!(least < 0.2, "{least}");
        let step = largest_step(&shown);
        let finer = largest_step(&orbit(&hub(), &robot, 4 * 360));
        let finest = largest_step(&orbit(&hub(), &robot, 16 * 360));
        assert!(
            finer < 0.35 * step && finest < 0.35 * finer,
            "{step} {finer} {finest}"
        );
        let from_behind_the_hub = &shown[180];
        assert!(from_behind_the_hub.iter().any(|&shown| shown < 0.5));
        let from_beyond_the_robot = &shown[0];
        assert!(from_beyond_the_robot.iter().all(|&shown| shown == 1.0));
    }

    const CLEARED_OPACITY: f32 = 0.15;
    const PIXEL_M: f32 = 0.01;

    fn outline_of(robot: &RobotBox) -> Outline {
        Outline {
            middle: robot.middle.with_y(0.14),
            rotation: Quat::from_rotation_y(robot.yaw),
            half: Vec2::new(0.425, 0.47),
            opacity: 1.0,
        }
    }

    /// How much of the outline the hub shows at each of its surface points, as `field.wesl`
    /// blends it: by how much the hub hides what is behind it there.
    fn outline_shown(eye: Vec3, robot: &RobotBox) -> Vec<(Vec3, f32)> {
        let presence = settled(&hub(), &Sight { eye, robot: *robot });
        let outline_at = outline_of(robot);
        surface(&hub(), 40)
            .into_iter()
            .map(|point| {
                let cleared = if presence.clear > 0.0 {
                    presence.clear * clearing(eye, point, robot)
                } else {
                    0.0
                };
                let opacity = presence.opacity * (1.0 + (CLEARED_OPACITY - 1.0) * cleared);
                let shown = outline(eye, point, &outline_at, PIXEL_M) * hides(opacity);
                let shown = presence.outlined * shown;
                (point, shown)
            })
            .collect()
    }

    #[test]
    fn the_outline_is_in_the_bumper_green() {
        let [r, g, b] = crate::look::BUMPER;
        let line = format!("const GREEN = vec3<f32>({r}.0, {g}.0, {b}.0) / 255.0;");
        assert!(include_str!("field.wesl").contains(&line), "{line}");
    }

    #[test]
    fn a_hub_the_robot_is_close_to_shows_the_outline_where_it_hides_the_robot() {
        let robot = robot_at(1.15, 0.0, 0.2);
        let eye = robot.middle + Vec3::new(-6.8, 4.4, 0.6);
        assert_eq!(settled(&hub(), &Sight { eye, robot }).clear, 0.0);
        let shown = outline_shown(eye, &robot);
        let lines = shown.iter().filter(|(_, shown)| *shown > 0.5).count();
        assert!(lines > 0, "{lines}");
        for (point, shown) in shown {
            if shown > 0.0 {
                let way = (point - eye).normalize();
                let miss = (eye + way * (robot.middle - eye).dot(way)).distance(robot.middle);
                assert!(miss < robot.reach(), "{point}");
            }
        }
    }

    #[test]
    fn a_hub_that_clears_or_fades_shows_no_outline_there() {
        let robot = robot_at(2.0, 0.0, 0.3);
        let eye = chase(&robot, 1.0);
        let presence = settled(&hub(), &Sight { eye, robot });
        assert!(presence.clear > 0.0 && presence.clear == 1.0);
        let mut cleared = 0;
        for (point, shown) in outline_shown(eye, &robot) {
            if clearing(eye, point, &robot) > 0.6 {
                cleared += 1;
                assert_eq!(shown, 0.0, "{point}");
            }
        }
        assert!(cleared > 0);

        let near = robot_at(1.05, 0.0, 0.0);
        let close = Vec3::new(-0.7, 1.85, 0.0);
        let sight = Sight {
            eye: close,
            robot: near,
        };
        assert_eq!(settled(&hub(), &sight).opacity, 0.0);
        let shown = outline_shown(close, &near);
        assert!(shown.iter().all(|(_, shown)| *shown == 0.0));
    }

    #[test]
    fn a_hub_the_robot_touches_from_the_camera_side_shows_no_outline() {
        for yaw in [0.0f32, 0.3, -0.25] {
            let reach = 0.44 * (yaw.cos() + yaw.sin().abs());
            let robot = robot_at(HUB_HIGH.x + reach + 0.01, 0.0, yaw);
            for (turn, up) in [(0.0, 2.6), (0.5, 2.6), (-0.6, 1.4), (0.0, 0.8), (1.2, 2.0)] {
                let (sin, cos) = f32::sin_cos(turn);
                let eye = robot.middle + Vec3::new(4.0 * cos, up, 4.0 * sin);
                for (point, shown) in outline_shown(eye, &robot) {
                    assert_eq!(shown, 0.0, "{yaw} {turn} {up}: {point}");
                }
            }
        }
    }

    #[test]
    fn a_surface_shows_the_outline_only_from_a_little_in_front_of_it() {
        let robot = robot_at(0.0, 0.0, 0.0);
        let outline_at = outline_of(&robot);
        let eye = Vec3::new(-3.0, 3.0, 0.0);
        let edge = Vec3::new(0.425, 0.14, 0.0);
        let way = (edge - eye).normalize();
        let at = |before: f32| outline(eye, edge - way * before, &outline_at, PIXEL_M);
        assert_eq!(at(0.09), 0.0);
        assert!(at(0.15) > 0.0 && at(0.15) < 0.1, "{}", at(0.15));
        assert!(at(0.45) > 0.8, "{}", at(0.45));
        assert!(at(2.0) > 0.8, "{}", at(2.0));
    }

    #[test]
    fn a_structure_that_hides_the_robot_is_gone_before_the_camera_gets_to_it() {
        let robot = robot_at(2.0, 0.0, 0.0);
        let mut before = 1.0;
        for step in 0..=240 {
            let eye = Vec3::new(-5.0 + 0.02 * step as f32, 1.9, 0.0);
            let presence = settled(&hub(), &Sight { eye, robot });
            assert!((before - presence.opacity).abs() < 0.2, "{step}");
            before = presence.opacity;
            if step == 240 {
                assert_eq!((presence.opacity, presence.footprint), (0.0, 1.0));
            }
        }
    }

    #[test]
    fn a_structure_right_behind_the_camera_stays_whole() {
        let robot = robot_at(3.0, 0.0, 0.0);
        let eye = Vec3::new(0.65, 1.2, 0.0);
        let presence = settled(&hub(), &Sight { eye, robot });
        assert!(presence.is_close);
        assert_eq!((presence.opacity, presence.clear), (1.0, 0.0));
    }

    /// Where a surface keeps too much of itself to show the robot through it, the outline shows.
    #[test]
    fn at_every_opacity_the_robot_or_its_outline_shows() {
        for step in 0..=100 {
            let opacity = step as f32 / 100.0;
            let outline = OUTLINE_LINE * hides(opacity) * opacity;
            assert!((1.0 - opacity).max(outline) >= 0.4, "{opacity}");
        }
    }
}
