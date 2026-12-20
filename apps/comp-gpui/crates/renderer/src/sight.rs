//! Which structures of the field stand between the camera and what the driver has to see.

use bevy::math::Vec3;

const FADE_S: f64 = 0.25;
/// A structure stays faded this long after it last blocked the view, so that one at the edge of
/// it does not flicker.
const HOLD_S: f64 = 0.3;
const GHOST_OPACITY: f32 = 0.12;
/// What lies this close to a seen point is behind or around it, not in front.
const REACHED: f32 = 0.97;
/// The camera swings through structures faster than they could fade once they block the view, so
/// they also go with its distance, between these two.
const GONE_AT_M: f32 = 0.3;
const WHOLE_AT_M: f32 = 2.0;

pub struct Obstacle {
    pub low: Vec3,
    pub high: Vec3,
    /// A structure that the robot has passed on one side is in the way as well: while it is the
    /// nearer of the two, it counts as this much wider on both sides.
    pub margin_when_near: f32,
}

impl Obstacle {
    /// How much of it may show this close to the camera.
    fn clearance(&self, eye: Vec3) -> f32 {
        let distance = eye.distance(eye.clamp(self.low, self.high));
        ((distance - GONE_AT_M) / (WHOLE_AT_M - GONE_AT_M)).clamp(0.0, 1.0)
    }

    fn blocks(&self, eye: Vec3, point: Vec3, margin: f32) -> bool {
        let low = self.low - Vec3::Z * margin;
        let high = self.high + Vec3::Z * margin;
        let way = point - eye;
        let (mut enter, mut leave) = (0.0f32, REACHED);
        for axis in 0..3 {
            if way[axis].abs() < 1e-9 {
                if eye[axis] < low[axis] || eye[axis] > high[axis] {
                    return false;
                }
                continue;
            }
            let a = (low[axis] - eye[axis]) / way[axis];
            let b = (high[axis] - eye[axis]) / way[axis];
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        enter < leave
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blocking {
    /// It stands at the robot or nearer: the driver does not need to see it at all.
    Near,
    /// It stands past the robot, over the path.
    Beyond,
}

/// How much of a structure is left to see.
#[derive(Debug)]
pub struct Presence {
    pub opacity: f32,
    /// How much the mark it leaves on the carpet shows.
    pub footprint: f32,
    faded_opacity: f32,
    faded_footprint: f32,
    blocking: Option<Blocking>,
    hold_s: f64,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            footprint: 0.0,
            faded_opacity: 1.0,
            faded_footprint: 0.0,
            blocking: None,
            hold_s: 0.0,
        }
    }
}

pub struct Sight<'a> {
    pub eye: Vec3,
    /// The middle of the robot.
    pub robot: Vec3,
    pub points: &'a [Vec3],
}

impl Presence {
    pub fn step(&mut self, dt: f64, obstacle: &Obstacle, sight: Option<&Sight>) {
        let blocking = sight.and_then(|sight| {
            let distance = sight.eye.distance(obstacle.low.midpoint(obstacle.high));
            let robot_distance = sight.eye.distance(sight.robot);
            let (blocking, margin) = if distance < robot_distance + 0.3 {
                (Blocking::Near, obstacle.margin_when_near)
            } else {
                (Blocking::Beyond, 0.0)
            };
            sight
                .points
                .iter()
                .any(|&point| obstacle.blocks(sight.eye, point, margin))
                .then_some(blocking)
        });
        if blocking.is_some() {
            self.blocking = blocking;
            self.hold_s = HOLD_S;
        } else {
            self.hold_s -= dt;
            if self.hold_s <= 0.0 {
                self.blocking = None;
            }
        }
        let (opacity, footprint) = match self.blocking {
            None => (1.0, 0.0),
            Some(Blocking::Near) => (0.0, 1.0),
            Some(Blocking::Beyond) => (GHOST_OPACITY, 0.0),
        };
        let most = (dt / FADE_S) as f32;
        self.faded_opacity += (opacity - self.faded_opacity).clamp(-most, most);
        self.faded_footprint += (footprint - self.faded_footprint).clamp(-most, most);
        let clearance = sight.map_or(1.0, |sight| obstacle.clearance(sight.eye));
        self.opacity = self.faded_opacity * clearance;
        self.footprint = self.faded_footprint.max(1.0 - clearance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: Obstacle = Obstacle {
        low: Vec3::new(-0.6, 0.0, -0.6),
        high: Vec3::new(0.6, 3.0, 0.6),
        margin_when_near: 2.0,
    };

    fn run(presence: &mut Presence, seconds: f64, eye: Vec3, robot: Vec3, points: &[Vec3]) {
        for _ in 0..(seconds * 100.0) as usize {
            let sight = Sight { eye, robot, points };
            presence.step(0.01, &HUB, Some(&sight));
        }
    }

    #[test]
    fn a_structure_before_the_robot_goes_and_one_past_it_becomes_a_ghost() {
        let mut presence = Presence::default();
        let (eye, far) = (Vec3::new(-4.0, 3.0, 0.0), Vec3::new(2.0, 0.3, 0.0));
        run(&mut presence, 0.3, eye, far, &[far]);
        assert_eq!((presence.opacity, presence.footprint), (0.0, 1.0));

        let mut presence = Presence::default();
        let robot = Vec3::new(-2.0, 0.3, 0.0);
        run(&mut presence, 0.3, eye, robot, &[robot]);
        assert_eq!(presence.opacity, 1.0);
        run(&mut presence, 0.3, eye, robot, &[robot, far]);
        assert_eq!((presence.opacity, presence.footprint), (0.12, 0.0));
    }

    #[test]
    fn a_structure_to_the_side_goes_only_once_the_robot_is_past_it() {
        let mut presence = Presence::default();
        let beside = |x: f32| Vec3::new(x, 0.3, 2.0);
        run(
            &mut presence,
            0.3,
            beside(-6.0),
            beside(-1.0),
            &[beside(-1.0), beside(2.0)],
        );
        assert_eq!(presence.opacity, 1.0);
        run(
            &mut presence,
            0.3,
            beside(-3.0),
            beside(2.0),
            &[beside(2.0)],
        );
        assert_eq!(presence.opacity, 0.0);
    }

    #[test]
    fn a_structure_is_gone_before_the_camera_gets_to_it() {
        let mut presence = Presence::default();
        let robot = Vec3::new(-1.0, 0.3, 4.0);
        let mut before = 1.0;
        for step in 0..60 {
            let eye = Vec3::new(-5.0 + 0.08 * step as f32, 2.0, 0.0);
            let sight = Sight {
                eye,
                robot,
                points: &[],
            };
            presence.step(0.01, &HUB, Some(&sight));
            assert!(before - presence.opacity < 0.06);
            before = presence.opacity;
        }
        assert_eq!((presence.opacity, presence.footprint), (0.0, 1.0));
    }

    #[test]
    fn a_structure_comes_back_only_once_the_view_stays_clear() {
        let mut presence = Presence::default();
        let (eye, robot) = (Vec3::new(-4.0, 3.0, 0.0), Vec3::new(2.0, 0.3, 0.0));
        let clear = Vec3::new(2.0, 0.3, 8.0);
        run(&mut presence, 0.3, eye, robot, &[robot]);
        for _ in 0..5 {
            run(&mut presence, 0.2, eye, robot, &[clear]);
            assert_eq!(presence.opacity, 0.0);
            run(&mut presence, 0.02, eye, robot, &[robot]);
        }
        run(&mut presence, 0.6, eye, robot, &[clear]);
        assert_eq!((presence.opacity, presence.footprint), (1.0, 0.0));
    }
}
