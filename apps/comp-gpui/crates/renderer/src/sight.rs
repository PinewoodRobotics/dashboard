//! What of the field stands between the camera and the robot. A structure that hides much of the
//! robot turns see-through as a whole, and solid again once it no longer does. A trench and the
//! low parts of the field never do. Whatever hides the robot draws the outline of its bumper over
//! itself. How much is hidden goes by the triangles as they are drawn: each line of sight to what
//! the camera would see of the robot either meets one or does not.

use bevy::math::{Quat, Vec2, Vec3};

use crate::cover::Cover;

/// How much of itself a structure that hides the robot keeps.
pub const FADED_OPACITY: f32 = 0.35;
/// The share of the robot that has to be hidden for structures to fade, and the share below which
/// they are solid again.
const FADES: (f32, f32) = (0.4, 0.2);
/// The same for the outline.
const OUTLINES: (f32, f32) = (0.1, 0.05);
const EASE_S: f32 = 0.3;
/// How long the robot has to stay in view for a structure to come back or the outline to go.
const HOLD_S: f32 = 0.5;
/// The same for a structure that hides next to nothing of it any more.
const CLEAR_HOLD_S: f32 = 0.1;
/// Lines of sight along each side of a square around the robot. More than half of them miss it.
const LINES: usize = 18;
/// Surfaces this near the camera give way to it, from not at all to entirely, as in `field.wesl`.
const DISSOLVED_M: (f32, f32) = (0.25, 0.1);
/// What touches the robot does not hide it.
const TOUCHES_M: f32 = 0.02;

pub struct Obstacle {
    pub cover: Cover,
    pub stays_whole: bool,
}

/// Turned about the vertical by `yaw` as the robot is in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RobotBox {
    pub middle: Vec3,
    pub half: Vec3,
    pub yaw: f32,
}

impl RobotBox {
    fn to_local(self, v: Vec3) -> Vec3 {
        let (sin, cos) = self.yaw.sin_cos();
        Vec3::new(cos * v.x - sin * v.z, v.y, sin * v.x + cos * v.z)
    }

    /// Where along `way` the line comes to the box.
    fn met_at(&self, from: Vec3, way: Vec3) -> Option<f32> {
        let from = self.to_local(from - self.middle);
        let way = self
            .to_local(way)
            .map(|c| if c.abs() < 1e-6 { 1e-6 } else { c });
        let (a, b) = ((-self.half - from) / way, (self.half - from) / way);
        let enter = a.min(b).max_element();
        (enter > 0.0 && enter <= a.max(b).min_element()).then_some(enter)
    }
}

pub struct Sight {
    pub eye: Vec3,
    /// What the robot fills: its bumper, and what stands inside it.
    pub robot: [RobotBox; 2],
}

impl Sight {
    /// Lines from the camera to all it would see of the robot if nothing were in the way, evenly
    /// spread over the picture.
    fn lines(&self) -> Vec<[Vec3; 2]> {
        let [bumper, body] = &self.robot;
        let middle = body.middle;
        let reach = bumper.middle.distance(middle) + bumper.half.length();
        let reach = reach.max(body.half.length());
        let ahead = (middle - self.eye).normalize_or(Vec3::NEG_Y);
        let right = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(ahead);
        let at = |step: usize| ((2 * step + 1) as f32 / LINES as f32 - 1.0) * reach;
        let mut lines = Vec::new();
        for i in 0..LINES {
            for j in 0..LINES {
                let way = middle + right * at(i) + up * at(j) - self.eye;
                let met = self.robot.iter().filter_map(|b| b.met_at(self.eye, way));
                let met = met.fold(f32::INFINITY, f32::min);
                let length = way.length();
                let (from, to) = (DISSOLVED_M.1 / length, met - TOUCHES_M / length);
                if met.is_finite() && from < to {
                    lines.push([from, to].map(|at| self.eye + way * at));
                }
            }
        }
        lines
    }
}

/// Eases on and off. It goes off only after it was let go of for a while.
#[derive(Default)]
struct Latch {
    is_on: bool,
    idle_s: f32,
    eased: f32,
}

impl Latch {
    fn step(&mut self, dt: f32, on: bool, off: bool, hold_s: f32) {
        if on {
            self.is_on = true;
        }
        self.idle_s = if off && !on { self.idle_s + dt } else { 0.0 };
        if self.idle_s >= hold_s {
            self.is_on = false;
        }
        let goal = if self.is_on { 1.0 } else { 0.0 };
        let most = dt / EASE_S;
        self.eased += (goal - self.eased).clamp(-most, most);
    }

    fn amount(&self) -> f32 {
        smoothstep(0.0, 1.0, self.eased)
    }
}

struct Watched {
    obstacle: Obstacle,
    fade: Latch,
    is_before_robot: bool,
    is_close: bool,
}

#[derive(Default)]
pub struct Lookout {
    watched: Vec<Watched>,
    outline: Latch,
}

impl Lookout {
    pub fn new(obstacles: Vec<Obstacle>) -> Self {
        assert!(obstacles.len() <= u32::BITS as usize);
        let watched = obstacles.into_iter().map(|obstacle| Watched {
            obstacle,
            fade: Latch::default(),
            is_before_robot: false,
            is_close: false,
        });
        Self {
            watched: watched.collect(),
            outline: Latch::default(),
        }
    }

    pub fn step(&mut self, dt: f64, sight: Option<&Sight>) {
        let dt = dt as f32;
        let lines = sight.map(Sight::lines).unwrap_or_default();
        // For each line a bit for each obstacle in its way.
        let mut blocked = vec![0u32; lines.len()];
        for (index, watched) in self.watched.iter_mut().enumerate() {
            let Obstacle { cover, stays_whole } = &watched.obstacle;
            watched.is_close = !stays_whole
                && sight.is_some_and(|sight| cover.distance(sight.eye) < DISSOLVED_M.0);
            watched.is_before_robot = false;
            for ([from, to], blocked) in lines.iter().zip(&mut blocked) {
                if cover.may_block(*from, *to) {
                    watched.is_before_robot = true;
                    *blocked |= u32::from(cover.blocks(*from, *to)) << index;
                }
            }
        }
        let share = |by: u32| {
            let count = blocked.iter().filter(|&&blocked| blocked & by != 0);
            count.count() as f32 / lines.len().max(1) as f32
        };

        let hidden = share(u32::MAX);
        self.outline
            .step(dt, hidden >= OUTLINES.0, hidden < OUTLINES.1, HOLD_S);

        let mut solid = 0u32;
        for (index, watched) in self.watched.iter().enumerate() {
            let is_solid = !watched.obstacle.stays_whole && !watched.fade.is_on;
            solid |= u32::from(is_solid) << index;
        }
        // Only as many fade as it takes to see the robot, those that hide the most of it first.
        let mut fading = 0u32;
        while share(solid) >= FADES.0 {
            let most = (0..self.watched.len())
                .map(|index| 1u32 << index)
                .filter(|own| solid & own != 0)
                .max_by(|a, b| share(*a).total_cmp(&share(*b)))
                .expect("something hides the robot");
            solid &= !most;
            fading |= most;
        }
        for (index, watched) in self.watched.iter_mut().enumerate() {
            let own = 1u32 << index;
            let is_out_of_the_way = share(own) < OUTLINES.1;
            let is_clear = is_out_of_the_way || share(solid | own) < FADES.1;
            let hold_s = if is_out_of_the_way { CLEAR_HOLD_S } else { HOLD_S };
            watched.fade.step(dt, fading & own != 0, is_clear, hold_s);
        }
    }

    pub fn opacity(&self, index: usize) -> f32 {
        let faded = self.watched[index].fade.amount();
        (1.0 - faded) + FADED_OPACITY * faded
    }

    /// Whether the camera is so close that some of its surfaces give way.
    pub fn is_close(&self, index: usize) -> bool {
        self.watched[index].is_close
    }

    /// Whether the robot's outline may have to be drawn on it.
    pub fn is_before_robot(&self, index: usize) -> bool {
        self.watched[index].is_before_robot
    }

    /// How much of the robot's outline shows.
    pub fn outlined(&self) -> f32 {
        self.outline.amount()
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

/// How much of the outline a surface at `point` shows where a pixel covers `pixel_m` of the outline's plane.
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

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::tests::{quad, sides, solid};

    const FRAME_S: f64 = 1.0 / 60.0;

    fn obstacle(triangles: Vec<[Vec3; 3]>, stays_whole: bool) -> Obstacle {
        Obstacle {
            cover: Cover::new(triangles),
            stays_whole,
        }
    }

    /// Open at the top and with a pole far above it, like the hub.
    fn hub_at(x: f32) -> Obstacle {
        let at = Vec3::X * x;
        let half = Vec3::new(0.6, 0.0, 0.6);
        let mut triangles = sides(at - half, at + half + Vec3::Y * 1.8);
        let pole = Vec3::new(0.02, 0.0, 0.02);
        let foot = at + half + Vec3::Y * 1.8;
        triangles.extend(solid(foot - pole, foot + pole + Vec3::Y * 1.2));
        obstacle(triangles, false)
    }

    fn trench() -> Obstacle {
        let (low, high) = (Vec3::new(-0.2, 0.46, 2.45), Vec3::new(0.2, 0.74, 4.12));
        obstacle(solid(low, high), true)
    }

    /// Stands upright across the view of a camera at -x, from `from` to `to` in z.
    fn board(x: f32, from: f32, to: f32) -> Obstacle {
        let corner = |y: f32, z: f32| Vec3::new(x, y, z);
        let corners = [
            corner(0.0, from),
            corner(0.0, to),
            corner(6.0, to),
            corner(6.0, from),
        ];
        obstacle(quad(corners).into(), false)
    }

    fn robot_at(x: f32, z: f32) -> [RobotBox; 2] {
        [(0.08, 0.44, 0.06), (0.27, 0.35, 0.27)].map(|(y, across, up)| RobotBox {
            middle: Vec3::new(x, y, z),
            half: Vec3::new(across, up, across),
            yaw: 0.3,
        })
    }

    /// From where the camera is around the robot, as far off and as high as it usually is.
    fn seen_from(robot: [RobotBox; 2], turn: f32) -> Sight {
        let (sin, cos) = turn.sin_cos();
        let eye = robot[1].middle + Vec3::new(-4.4 * cos, 3.4, 4.4 * sin);
        Sight { eye, robot }
    }

    fn hidden(sight: &Sight, obstacle: &Obstacle) -> f32 {
        let lines = sight.lines();
        let blocked = lines
            .iter()
            .filter(|[from, to]| obstacle.cover.blocks(*from, *to));
        blocked.count() as f32 / lines.len() as f32
    }

    /// How solid each obstacle is and how much of the outline shows, after a while.
    fn settled(obstacles: Vec<Obstacle>, sight: &Sight) -> (Vec<f32>, f32) {
        let count = obstacles.len();
        let mut lookout = Lookout::new(obstacles);
        for _ in 0..60 {
            lookout.step(FRAME_S, Some(sight));
        }
        let opacities = (0..count).map(|index| lookout.opacity(index));
        (opacities.collect(), lookout.outlined())
    }

    #[test]
    fn the_shader_has_the_same_numbers() {
        let shader = include_str!("field.wesl");
        for line in [
            format!("const DISSOLVED_BEFORE_M = {:?};", DISSOLVED_M.0),
            format!("const DISSOLVED_AT_M = {:?};", DISSOLVED_M.1),
            format!("const OUTLINE_CORNER_M = {OUTLINE_CORNER_M:?};"),
            format!("const OUTLINE_BEFORE_M = {OUTLINE_BEFORE_M:?};"),
            format!("const OUTLINE_OVER_M = {OUTLINE_OVER_M:?};"),
            format!("const OUTLINE_WALL_M = {OUTLINE_WALL_M:?};"),
            format!("const OUTLINE_LINE = {OUTLINE_LINE:?};"),
            format!("const OUTLINE_FILL = {OUTLINE_FILL:?};"),
            format!("const OUTLINE_LINE_PX = {OUTLINE_LINE_PX:?};"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn the_outline_is_in_the_bumper_green() {
        let [r, g, b] = crate::look::BUMPER;
        let line = format!("const GREEN = vec3<f32>({r}.0, {g}.0, {b}.0) / 255.0;");
        assert!(include_str!("field.wesl").contains(&line), "{line}");
    }

    #[test]
    fn a_hub_beyond_or_beside_the_robot_stays_solid() {
        for robot in [robot_at(-1.1, 0.0), robot_at(0.0, 1.5), robot_at(0.4, -1.6)] {
            let sight = seen_from(robot, 0.0);
            assert_eq!(settled(vec![hub_at(0.0)], &sight), (vec![1.0], 0.0));
        }
    }

    #[test]
    fn a_hub_before_the_robot_fades_smoothly_but_never_away() {
        let mut lookout = Lookout::new(vec![hub_at(0.0), hub_at(7.0)]);
        let sight = seen_from(robot_at(1.2, 0.0), 0.0);
        assert!(hidden(&sight, &hub_at(0.0)) > 0.9);
        let mut before = 1.0;
        for _ in 0..60 {
            lookout.step(FRAME_S, Some(&sight));
            let now = lookout.opacity(0);
            assert!((0.0..0.07).contains(&(before - now)), "{before} {now}");
            assert_eq!(lookout.opacity(1), 1.0);
            before = now;
        }
        assert_eq!((before, lookout.outlined()), (FADED_OPACITY, 1.0));
        for _ in 0..60 {
            lookout.step(FRAME_S, None);
        }
        assert_eq!((lookout.opacity(0), lookout.outlined()), (1.0, 0.0));
    }

    #[test]
    fn a_robot_mostly_in_view_gets_its_outline_and_the_hub_stays_solid() {
        let behind = (0..80).map(|step| seen_from(robot_at(1.2, 0.02 * step as f32), 0.0));
        let mut checked = 0;
        for sight in behind {
            let share = hidden(&sight, &hub_at(0.0));
            if (0.12..0.38).contains(&share) {
                checked += 1;
                let (opacities, outlined) = settled(vec![hub_at(0.0)], &sight);
                assert_eq!((opacities[0], outlined), (1.0, 1.0), "{share}");
            }
        }
        assert!(checked > 5, "{checked}");
    }

    #[test]
    fn a_pole_or_a_hollow_before_the_robot_does_not_count_as_hiding_it() {
        let mut around_pole = hub_at(0.0);
        let robot = robot_at(0.0, 0.0);
        let into_the_hub = Sight {
            eye: Vec3::new(-0.5, 6.0, 0.3),
            robot,
        };
        assert_eq!(settled(vec![around_pole], &into_the_hub).0, [1.0]);

        let pole = Vec3::new(0.02, 0.0, 0.02);
        around_pole = obstacle(solid(-pole, pole + Vec3::Y * 4.0), false);
        let sight = seen_from(robot_at(1.0, 0.0), 0.0);
        assert!(
            around_pole
                .cover
                .may_block(sight.eye, sight.robot[1].middle)
        );
        assert_eq!(settled(vec![around_pole], &sight), (vec![1.0], 0.0));
    }

    /// How often the hub starts to fade or to come back as the camera moves.
    fn turns(robot: [RobotBox; 2], camera: impl Iterator<Item = f32>) -> (usize, usize) {
        let mut lookout = Lookout::new(vec![hub_at(0.0)]);
        let mut opacities = vec![1.0];
        for turn in camera {
            lookout.step(FRAME_S, Some(&seen_from(robot, turn)));
            opacities.push(lookout.opacity(0));
        }
        let moves = opacities.windows(2).map(|pair| pair[1] - pair[0]);
        let mut moves = moves.filter(|step| *step != 0.0).map(f32::signum);
        let (mut fades, mut returns, mut before) = (0, 0, 0.0);
        for way in moves.by_ref() {
            fades += usize::from(way < 0.0 && way != before);
            returns += usize::from(way > 0.0 && way != before);
            before = way;
        }
        (fades, returns)
    }

    /// Where the hub hides that share of the robot, as the camera turns away from behind the hub.
    fn turn_hiding(robot: [RobotBox; 2], share: f32) -> f32 {
        let turns = (0..2000).map(|step| 0.001 * step as f32);
        let mut hiding =
            turns.filter(|turn| hidden(&seen_from(robot, *turn), &hub_at(0.0)) < share);
        hiding.next().expect("it comes out from behind the hub")
    }

    #[test]
    fn a_hub_does_not_flicker_as_the_camera_sways_where_it_starts_to_fade() {
        let robot = robot_at(1.5, 0.0);
        for (share, seconds) in [(FADES.0, 20.0), (FADES.1, 20.0), (0.3, 20.0)] {
            let edge = turn_hiding(robot, share);
            for (reach, rate) in [(0.01, 40.0), (0.03, 9.0), (0.06, 14.0)] {
                let steps = (seconds / FRAME_S) as usize;
                let sway = (0..steps).map(|step| step as f32 * FRAME_S as f32);
                let sway = sway.map(|t| edge + reach * (rate * t).sin());
                let (fades, returns) = turns(robot, sway);
                assert!(fades <= 1 && returns <= fades, "{share} {reach} {rate}");
                assert!(
                    share != FADES.0 || (fades, returns) == (1, 0),
                    "{reach} {rate}"
                );
            }
        }
    }

    #[test]
    fn a_hub_fades_once_each_time_the_camera_goes_around() {
        let around = |step: usize| std::f32::consts::PI + step as f32 / 60.0;
        let steps = (2.0 * std::f32::consts::TAU * 60.0) as usize;
        assert_eq!(turns(robot_at(1.5, 0.0), (0..steps).map(around)), (2, 2));
    }

    #[test]
    fn a_trench_over_the_robot_stays_solid_and_shows_the_outline() {
        for (x, outlined) in [(-1.4, 0.0), (0.5, 1.0), (0.7, 1.0), (2.6, 0.0)] {
            let sight = seen_from(robot_at(x, 3.2), 0.0);
            assert_eq!(
                settled(vec![trench()], &sight),
                (vec![1.0], outlined),
                "{x}"
            );
        }
    }

    #[test]
    fn as_many_structures_fade_as_hide_the_robot() {
        let sight = seen_from(robot_at(3.0, 0.0), 0.0);
        let faded = FADED_OPACITY;
        let one_after_the_other = vec![board(0.0, -2.0, 2.0), board(1.0, -2.0, 2.0)];
        assert_eq!(settled(one_after_the_other, &sight), (vec![faded; 2], 1.0));
        let half_each = vec![board(0.0, -2.0, 0.0), board(1.0, 0.0, 2.0)];
        assert_eq!(settled(half_each, &sight), (vec![faded; 2], 1.0));
        let mostly_one = vec![board(0.0, -2.0, 0.03), board(1.0, 0.1, 2.0)];
        assert!((0.1..0.4).contains(&hidden(&sight, &mostly_one[1])));
        assert_eq!(settled(mostly_one, &sight), (vec![faded, 1.0], 1.0));
        let too_little_alone = [board(0.0, -2.0, -0.1), board(1.0, 0.1, 2.0)];
        for board in &too_little_alone {
            assert!(hidden(&sight, board) < FADES.0);
        }
        let (opacities, _) = settled(too_little_alone.into(), &sight);
        assert_eq!(
            opacities
                .iter()
                .filter(|opacity| **opacity == faded)
                .count(),
            1
        );
    }

    #[test]
    fn a_structure_comes_back_while_another_hides_a_little() {
        let behind_the_first = seen_from(robot_at(3.0, 0.0), 0.0);
        let mut lookout = Lookout::new(vec![board(0.0, -2.0, 0.5), board(0.0, 3.0, 4.0)]);
        for _ in 0..60 {
            lookout.step(FRAME_S, Some(&behind_the_first));
        }
        assert_eq!(lookout.opacity(0), FADED_OPACITY);
        let sight = (0..200)
            .map(|step| seen_from(robot_at(3.0, 2.0 + 0.01 * step as f32), 0.0))
            .find(|sight| hidden(sight, &board(0.0, 3.0, 4.0)) > 0.3)
            .expect("it drives behind the second");
        for _ in 0..60 {
            lookout.step(FRAME_S, Some(&sight));
        }
        assert_eq!((lookout.opacity(0), lookout.opacity(1)), (1.0, 1.0));
    }

    const PIXEL_M: f32 = 0.01;

    fn outline_of(robot: &RobotBox) -> Outline {
        Outline {
            middle: robot.middle.with_y(0.14),
            rotation: Quat::from_rotation_y(robot.yaw),
            half: Vec2::new(0.42, 0.42),
            opacity: 1.0,
        }
    }

    fn surface(low: Vec3, high: Vec3) -> impl Iterator<Item = Vec3> {
        const STEPS: usize = 40;
        let share = |step: usize| step as f32 / STEPS as f32;
        (0..6 * (STEPS + 1) * (STEPS + 1)).map(move |index| {
            let (axis, rest) = (index % 3, index / 3);
            let mut at = Vec3::ZERO;
            at[axis] = (rest % 2) as f32;
            at[(axis + 1) % 3] = share(rest / 2 % (STEPS + 1));
            at[(axis + 2) % 3] = share(rest / 2 / (STEPS + 1));
            low + at * (high - low)
        })
    }

    #[test]
    fn a_hub_shows_the_outline_only_where_it_hides_the_robot() {
        let (low, high) = (Vec3::new(-0.6, 0.0, -0.6), Vec3::new(0.6, 1.8, 0.6));
        let hiding = seen_from(robot_at(1.2, 0.0), 0.0);
        let mut lines = 0;
        for point in surface(low, high) {
            let shown = outline(hiding.eye, point, &outline_of(&hiding.robot[0]), PIXEL_M);
            lines += usize::from(shown > 0.5);
            if shown > 0.0 {
                let way = (point - hiding.eye).normalize();
                let middle = hiding.robot[0].middle;
                let along = (middle - hiding.eye).dot(way);
                assert!(
                    (hiding.eye + way * along).distance(middle) < 0.75,
                    "{point}"
                );
            }
        }
        assert!(lines > 0);
        for (robot, turn) in [(robot_at(-1.2, 0.0), 0.0), (robot_at(-1.2, 0.0), 0.5)] {
            let sight = seen_from(robot, turn);
            for point in surface(low, high) {
                let shown = outline(sight.eye, point, &outline_of(&robot[0]), PIXEL_M);
                assert_eq!(shown, 0.0, "{point}");
            }
        }
    }

    #[test]
    fn a_surface_shows_the_outline_only_from_a_little_in_front_of_it() {
        let outline_at = outline_of(&RobotBox {
            yaw: 0.0,
            ..robot_at(0.0, 0.0)[0]
        });
        let eye = Vec3::new(-3.0, 3.0, 0.0);
        let edge = Vec3::new(0.42, 0.14, 0.0);
        let way = (edge - eye).normalize();
        let at = |before: f32| outline(eye, edge - way * before, &outline_at, PIXEL_M);
        assert_eq!(at(0.09), 0.0);
        assert!(at(0.15) > 0.0 && at(0.15) < 0.1, "{}", at(0.15));
        assert!(at(0.45) > 0.8 && at(2.0) > 0.8, "{} {}", at(0.45), at(2.0));
    }
}
