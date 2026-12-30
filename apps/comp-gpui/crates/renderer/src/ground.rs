//! The bumps that robots drive over, and how the robot stands on one. In the scene's world frame,
//! where the bumps are ridges along z. `look.wesl` has the same bumps, for what is drawn on them.

use crate::centerline::ROBOT_HALF_M;

pub const RIDGE_X_M: f64 = 3.645;
pub const FOOT_M: f64 = 0.605;
pub const EDGE_M: f64 = 0.565;
const EDGE_HEIGHT_M: f64 = 0.0165;
const SLOPE: f64 = 0.265;
/// Beside the bumps stands the trench. Where a wrong pose puts the robot into it, the ground
/// levels out between these two rather than dropping off.
const LEVEL_FROM_M: f64 = 2.5;
const LEVEL_AT_M: f64 = 2.95;

const SAMPLES: usize = 32;
/// Each stance is the mean over this much to either side. The bumper clears the wheels by 15 mm,
/// which covers the 3 mm that the mean cuts off the ridge.
const SMOOTHING_M: f64 = 0.15;
const SMOOTHING_STEPS: i32 = 8;

/// The plane a robot stands on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stance {
    /// Above the carpet, at the middle of the robot.
    pub height: f64,
    /// How much it rises per meter of world x.
    pub slope: f64,
}

impl Stance {
    /// It follows from where the robot is alone, so it is as steady as the pose. The robot is a
    /// flat plate here, because its bumper nearly touches the carpet.
    pub fn at(x: f64, z: f64, heading: f64) -> Self {
        let level = ((z.abs() - LEVEL_FROM_M) / (LEVEL_AT_M - LEVEL_FROM_M)).clamp(0.0, 1.0);
        let share = 1.0 - level * level * (3.0 - 2.0 * level);
        let from_ridge = x.abs() - RIDGE_X_M;
        let reach = reach(heading);
        if share == 0.0 || from_ridge.abs() > FOOT_M + reach + SMOOTHING_M {
            return Self::default();
        }
        let (mut height, mut slope, mut total) = (0.0, 0.0, 0.0);
        for step in 1 - SMOOTHING_STEPS..SMOOTHING_STEPS {
            let aside = f64::from(step) / f64::from(SMOOTHING_STEPS);
            let weight = 1.0 - aside.abs();
            let plate = resting(from_ridge + aside * SMOOTHING_M, reach);
            height += weight * plate.height;
            slope += weight * plate.slope;
            total += weight;
        }
        Self {
            height: share * height / total,
            slope: share * slope / total * x.signum(),
        }
    }

    pub fn scaled(self, share: f64) -> Self {
        Self {
            height: self.height * share,
            slope: self.slope * share,
        }
    }
}

/// Half of the robot's extent along x, with the corners in its turning rounded off.
fn reach(heading: f64) -> f64 {
    const ROUNDING: f64 = 0.06;
    let (sin, cos) = heading.sin_cos();
    ROBOT_HALF_M * (sin.hypot(ROUNDING) + cos.hypot(ROUNDING))
}

fn bump_height(from_ridge: f64) -> f64 {
    let from_ridge = from_ridge.abs();
    if from_ridge > FOOT_M {
        0.0
    } else if from_ridge > EDGE_M {
        EDGE_HEIGHT_M * (FOOT_M - from_ridge) / (FOOT_M - EDGE_M)
    } else {
        EDGE_HEIGHT_M + SLOPE * (EDGE_M - from_ridge)
    }
}

/// A plate that leans like the ground under it does on the whole, and touches it from above.
fn resting(middle: f64, reach: f64) -> Stance {
    let (mut moment, mut spread) = (0.0, 0.0);
    for i in 0..SAMPLES {
        let along = reach * ((i as f64 + 0.5) / SAMPLES as f64 * 2.0 - 1.0);
        moment += along * bump_height(middle + along);
        spread += along * along;
    }
    let slope = moment / spread;
    let peaks = [-EDGE_M, 0.0, EDGE_M].map(|peak| peak - middle);
    let height = peaks
        .into_iter()
        .filter(|along| along.abs() < reach)
        .chain([-reach, reach])
        .map(|along| bump_height(middle + along) - slope * along)
        .fold(0.0, f64::max);
    Stance { height, slope }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    use super::*;

    const HEADINGS: [f64; 5] = [0.0, 0.2, FRAC_PI_4, 1.2, FRAC_PI_2];

    fn across_the_bump(step: f64) -> impl Iterator<Item = f64> {
        (0..(2.8 / step) as usize).map(move |i| RIDGE_X_M - 1.4 + i as f64 * step)
    }

    #[test]
    fn the_shaders_have_the_same_bump() {
        let shader = include_str!("look.wesl");
        for (name, value) in [
            ("RIDGE_X_M", RIDGE_X_M),
            ("FOOT_M", FOOT_M),
            ("EDGE_M", EDGE_M),
            ("EDGE_HEIGHT_M", EDGE_HEIGHT_M),
            ("SLOPE", SLOPE),
            ("LEVEL_FROM_M", LEVEL_FROM_M),
            ("LEVEL_AT_M", LEVEL_AT_M),
        ] {
            let line = format!("const {name} = {value:?};");
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn the_bumper_never_sinks_into_the_bump() {
        const BUMPER_ABOVE_WHEELS_M: f64 = 0.0155;
        for heading in HEADINGS {
            let (sin, cos) = heading.sin_cos();
            for x in across_the_bump(0.01) {
                let stance = Stance::at(x, 1.5, heading);
                for (a, b) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                    let corner = ROBOT_HALF_M * (a * cos + b * sin);
                    for i in 0..=100 {
                        let along = corner * f64::from(i) / 100.0;
                        let bumper = stance.height + stance.slope * along + BUMPER_ABOVE_WHEELS_M;
                        let ground = bump_height(x + along - RIDGE_X_M);
                        assert!(bumper > ground, "{heading} {x} {along}: {bumper} {ground}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_robot_climbs_leans_and_comes_down_without_a_jerk() {
        for heading in HEADINGS {
            let step = 2.0 / 120.0;
            let stances: Vec<_> = across_the_bump(step)
                .map(|x| Stance::at(x, 1.5, heading))
                .collect();
            for s in stances.windows(3) {
                let jerk = s[2].height - 2.0 * s[1].height + s[0].height;
                assert!(jerk.abs() < 0.001, "{jerk}");
                let jerk = s[2].slope - 2.0 * s[1].slope + s[0].slope;
                assert!(jerk.abs() < 0.002, "{jerk}");
            }
            let highest = stances.iter().fold(0.0f64, |a, s| a.max(s.height));
            assert!((0.15..0.17).contains(&highest), "{highest}");
            assert!(stances.iter().any(|s| s.slope > 0.13));
            assert!(stances.iter().any(|s| s.slope < -0.13));
        }
        let steps: Vec<_> = (0..240)
            .map(|i| Stance::at(3.3, 1.5, f64::from(i) * 6.0 / 120.0))
            .collect();
        for s in steps.windows(2) {
            assert!((s[1].height - s[0].height).abs() < 0.004);
        }
    }

    #[test]
    fn all_four_bumps_are_alike_and_the_carpet_is_level() {
        let stance = Stance::at(3.3, 1.5, 0.3);
        assert!(stance.height > 0.05 && stance.slope > 0.1);
        for (x, z, heading) in [(3.3, -1.5, 0.3), (-3.3, 1.5, -0.3), (-3.3, -1.5, 0.3 + PI)] {
            let other = Stance::at(x, z, heading);
            assert!((other.height - stance.height).abs() < 1e-9);
            assert!((other.slope - stance.slope * x.signum()).abs() < 1e-9);
        }
        for (x, z) in [(0.0, 0.0), (2.2, 1.5), (5.0, 1.5), (3.6, 3.1), (3.6, -3.1)] {
            assert_eq!(Stance::at(x, z, 0.5), Stance::default(), "{x} {z}");
        }
    }
}
