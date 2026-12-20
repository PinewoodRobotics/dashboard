//! The demo: the simulated drive of `drive-sim` in place of a robot, with a short match around
//! it. One lap is two runs. In the first a driver takes off, an AI takes over in teleop, the
//! driver takes the robot back while it spins and the link drops for a moment. The second is
//! autonomous and the change to teleop.

use std::sync::OnceLock;

use dash_core::autos::Pose;
use dash_core::drive_state::{Drive, DriveState};
use dash_core::match_model::{Aim, Header, Hub, Phase};
use drive_sim::{DURATION_S, DriveSim};
use protocol::DriveMode;

use crate::mock::{AutoAlign, LaneSignal, MatchState};

/// The simulated robot jumps back to its start when it starts over. By the end of this the view
/// is parked, where that does not show.
const STAND_S: f64 = 3.0;
const LINK_LOST: std::ops::Range<f64> = 19.0..21.5;
const GAP: std::ops::Range<f64> = 31.0..31.5;
const AUTO_ALIGN: std::ops::Range<f64> = 4.0..7.0;
const LANE_ALIGN: std::ops::Range<f64> = 9.0..13.0;
/// The inactive shift ends with this much warning.
const BUFFER_S: f64 = 3.0;

const PHASES: [(f64, Phase); 9] = [
    (0.0, Phase::PreMatch),
    (2.0, Phase::Shift1),
    (8.0, Phase::Shift2),
    (15.0, Phase::Endgame),
    (23.5, Phase::PostMatch),
    (25.0, Phase::PreMatch),
    (27.0, Phase::Autonomous),
    (31.5, Phase::Transition),
    (DURATION_S, Phase::PostMatch),
];

fn sim() -> &'static DriveSim {
    static SIM: OnceLock<DriveSim> = OnceLock::new();
    SIM.get_or_init(|| DriveSim::new(false))
}

/// A moment of the demo, in seconds of its lap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment(f64);

impl Moment {
    pub fn after(elapsed_s: f64) -> Self {
        Self(elapsed_s.rem_euclid(DURATION_S + STAND_S))
    }

    fn sim_t(self) -> f64 {
        self.0.min(DURATION_S - 0.01)
    }

    fn phase(self) -> usize {
        PHASES.iter().rposition(|(from, _)| *from <= self.0).unwrap_or(0)
    }

    /// When the first phase from `index` on starts that is not part of a match.
    fn match_end(index: usize) -> f64 {
        PHASES[index..]
            .iter()
            .find(|(_, phase)| matches!(phase, Phase::PreMatch | Phase::PostMatch))
            .map_or(DURATION_S, |(from, _)| *from)
    }

    pub fn link_is_up(self) -> bool {
        !LINK_LOST.contains(&self.0)
    }

    pub fn match_state(self) -> MatchState {
        let mut m = MatchState::seed();
        let index = self.phase();
        m.phase = PHASES[index].1;
        m.published = self.link_is_up();
        m.enabled = false;
        if matches!(m.phase, Phase::PreMatch | Phase::PostMatch) {
            return m;
        }
        let left = PHASES[index + 1].0 - self.0;
        m.enabled = !GAP.contains(&self.0);
        m.autonomous = m.phase == Phase::Autonomous;
        m.total_time_remaining_s = Self::match_end(index) - self.0;
        m.period_time_remaining_s = left;
        m.shift_time_remaining_s = left;
        m.shift_time_with_buffer_s = left + BUFFER_S;
        m.show_shift_indicator = m.phase != Phase::Endgame;
        (m.hub, m.header, m.aim) = match m.phase {
            Phase::Autonomous => (Hub::Both, Header::Purple, Aim::GpsAuto),
            Phase::Shift2 if left <= BUFFER_S => (Hub::Warning, Header::Yellow, Aim::GpsAuto),
            Phase::Shift2 => (Hub::Inactive, Header::Hidden, Aim::ShooterDisabled),
            Phase::Shift1 => (Hub::Active, Header::Green, Aim::GpsAuto),
            _ => (Hub::Both, Header::Green, Aim::ManualAiming),
        };
        if m.hub == Hub::Warning {
            m.show_buffer = true;
            m.buffer_remaining_s = left;
        }
        m
    }

    /// Straight from the simulation: today's topics cannot say that an AI drives in teleop.
    pub fn drive(self) -> Drive {
        let sim = sim().state(self.sim_t());
        let state = match PHASES[self.phase()].1 {
            Phase::PreMatch | Phase::PostMatch => DriveState::Parked,
            Phase::Autonomous if GAP.contains(&self.0) => DriveState::Hold,
            Phase::Autonomous => DriveState::Auto,
            Phase::Shift2 if sim.mode == DriveMode::Ai => DriveState::Fsd,
            _ => DriveState::Human,
        };
        Drive {
            state: Some(state),
            pose: sim.pose.map(|p| Pose::new(p.x, p.y, p.heading)),
            pose_is_live: sim.pose.is_some(),
            is_red: sim.is_red,
        }
    }

    pub fn path(self) -> &'static [[f32; 2]] {
        sim().planned_path(self.sim_t())
    }

    pub fn lane(self) -> LaneSignal {
        LaneSignal {
            adjusting_velocity: Some(LANE_ALIGN.contains(&self.0)),
        }
    }

    pub fn align(self) -> AutoAlign {
        let left = AUTO_ALIGN.end - self.0;
        AutoAlign {
            active: AUTO_ALIGN.contains(&self.0),
            distance_m: left.max(0.0) * 0.7,
            ready: left < 0.7,
            ..AutoAlign::seed()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap() -> impl Iterator<Item = Moment> {
        (0..).map(|i| f64::from(i) * 0.02).take_while(|t| *t < DURATION_S + STAND_S).map(Moment)
    }

    #[test]
    fn the_match_around_the_drive_fits_it() {
        for at in lap() {
            let (m, drive) = (at.match_state(), at.drive());
            let driven = matches!(
                drive.state,
                Some(DriveState::Human | DriveState::Auto | DriveState::Fsd)
            );
            assert_eq!(m.enabled, driven, "{at:?}");
            assert_eq!(m.autonomous && m.enabled, drive.state == Some(DriveState::Auto), "{at:?}");
            assert!(m.total_time_remaining_s >= 0.0 && m.period_time_remaining_s >= 0.0);
        }
    }

    #[test]
    fn the_jump_back_to_the_start_is_parked() {
        let states: Vec<_> = lap().map(|at| (at.0, at.drive())).collect();
        for pair in states.windows(2) {
            let [(_, a), (t, b)] = [pair[0], pair[1]];
            if let (Some(a), Some(b)) = (a.pose, b.pose) {
                assert!((a.x - b.x).hypot(a.y - b.y) < 0.1, "a jump at {t}");
            }
        }
        let parked = |at: &(f64, Drive)| at.1.state == Some(DriveState::Parked);
        assert!(states.iter().rev().take(140).all(parked));
        assert!(states.iter().take(90).all(parked));
        assert_eq!(Moment::after(DURATION_S + STAND_S + 1.0), Moment(1.0));
    }
}
