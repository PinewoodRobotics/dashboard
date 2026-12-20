//! The demo: the simulated drive of `drive-sim` in place of a robot, with a short match around
//! it, as the `/dash` values a robot with FSD would send. One lap is two runs. In the first a
//! driver takes off, an AI takes over in teleop, the driver takes the robot back while it spins
//! and the robot's data stops for a moment. The second is autonomous and the change to teleop.

use std::sync::OnceLock;

use dash_core::dash::DriveState;
use dash_core::dash::wire::{DashClock, DashMotion, Period};
use drive_sim::{DURATION_S, DriveSim};
use protocol::DriveMode;

/// The simulated robot jumps back to its start when it starts over. By the end of this the view
/// is parked, where that does not show.
const STAND_S: f64 = 3.0;
pub const LAP_S: f64 = DURATION_S + STAND_S;
const DATA_LOST: std::ops::Range<f64> = 19.0..21.5;
const GAP: std::ops::Range<f64> = 31.0..31.5;
const FSD: std::ops::Range<f64> = 8.0..15.0;
const VELOCITY_DT: f64 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Parked,
    Teleop { ends: f64 },
    Auto { ends: f64 },
}

const PARTS: [(f64, Part); 6] = [
    (0.0, Part::Parked),
    (2.0, Part::Teleop { ends: 23.5 }),
    (23.5, Part::Parked),
    (27.0, Part::Auto { ends: GAP.start }),
    (GAP.end, Part::Teleop { ends: DURATION_S }),
    (DURATION_S, Part::Parked),
];

fn sim() -> &'static DriveSim {
    static SIM: OnceLock<DriveSim> = OnceLock::new();
    SIM.get_or_init(|| DriveSim::new(false))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment(f64);

impl Moment {
    pub fn after(elapsed_s: f64) -> Self {
        Self(elapsed_s.rem_euclid(LAP_S))
    }

    pub fn seconds(self) -> f64 {
        self.0
    }

    fn sim_t(self) -> f64 {
        self.0.min(DURATION_S - 0.01)
    }

    fn part(self) -> Part {
        PARTS.iter().rev().find(|(from, _)| *from <= self.0).map_or(Part::Parked, |p| p.1)
    }

    pub fn data_flows(self) -> bool {
        !DATA_LOST.contains(&self.0)
    }

    pub fn drive_state(self) -> DriveState {
        match self.part() {
            Part::Parked => DriveState::Parked,
            Part::Auto { .. } if GAP.contains(&self.0) => DriveState::Hold,
            Part::Auto { .. } => DriveState::Auto,
            Part::Teleop { .. } if FSD.contains(&self.0) && sim().state(self.sim_t()).mode == DriveMode::Ai => {
                DriveState::Fsd
            }
            Part::Teleop { .. } => DriveState::Human,
        }
    }

    pub fn is_red(self) -> Option<bool> {
        sim().state(self.sim_t()).is_red
    }

    pub fn clock(self) -> DashClock {
        let (period, running, left) = match self.part() {
            Part::Parked => return DashClock::NONE,
            Part::Auto { .. } if GAP.contains(&self.0) => (Period::Teleop, false, DURATION_S - GAP.end),
            Part::Auto { ends } => (Period::Auto, true, ends - self.0),
            Part::Teleop { ends } => (Period::Teleop, true, ends - self.0),
        };
        DashClock {
            period,
            running,
            remaining_s: left.max(0.0).ceil() as u16,
        }
    }

    pub fn motion(self) -> Option<DashMotion> {
        let t = self.sim_t();
        let pose = sim().state(t).pose?;
        let next = sim().state((t + VELOCITY_DT).min(DURATION_S - 0.01)).pose.unwrap_or(pose);
        let dt = VELOCITY_DT as f32;
        let turn = (next.heading - pose.heading + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        Some(DashMotion {
            x: pose.x as f32,
            y: pose.y as f32,
            heading: pose.heading as f32,
            vx: (next.x - pose.x) as f32 / dt,
            vy: (next.y - pose.y) as f32 / dt,
            omega: turn as f32 / dt,
            localized: true,
        })
    }

    pub fn path(self) -> &'static [[f32; 2]] {
        sim().planned_path(self.sim_t())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap() -> impl Iterator<Item = Moment> {
        (0..).map(|i| f64::from(i) * 0.02).take_while(|t| *t < LAP_S).map(Moment)
    }

    #[test]
    fn the_clock_runs_only_while_a_match_does() {
        for at in lap() {
            let (c, state) = (at.clock(), at.drive_state());
            let driven = matches!(state, DriveState::Human | DriveState::Auto | DriveState::Fsd);
            assert_eq!(c.running, driven, "{at:?}");
            assert_eq!(c.period == Period::Auto, state == DriveState::Auto, "{at:?}");
            assert_eq!(c.has_clock(), state != DriveState::Parked, "{at:?}");
        }
    }

    #[test]
    fn the_jump_back_to_the_start_is_parked() {
        let states: Vec<_> = lap().map(|at| (at.0, at.drive_state(), at.motion())).collect();
        for pair in states.windows(2) {
            let [(_, _, a), (t, _, b)] = [pair[0], pair[1]];
            if let (Some(a), Some(b)) = (a, b) {
                assert!((a.x - b.x).hypot(a.y - b.y) < 0.1, "a jump at {t}");
            }
        }
        let parked = |at: &(f64, DriveState, Option<DashMotion>)| at.1 == DriveState::Parked;
        assert!(states.iter().rev().take(140).all(parked));
        assert!(states.iter().take(90).all(parked));
        assert_eq!(Moment::after(LAP_S + 1.0), Moment(1.0));
    }

    #[test]
    fn velocity_matches_the_motion() {
        let at = Moment(5.0);
        let (a, b) = (at.motion().unwrap(), Moment(5.0 + VELOCITY_DT).motion().unwrap());
        assert!((a.x + a.vx * VELOCITY_DT as f32 - b.x).abs() < 1e-3);
    }
}
