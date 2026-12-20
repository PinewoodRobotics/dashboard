//! What the robot is doing and who drives it. The robot is to publish this itself one day; until
//! then [`DriveAdapter`] works it out from the topics it publishes now, and is all there is to
//! replace.

use crate::match_model::{MatchModel, Phase};
use crate::autos::Pose;

/// With the numbers the robot is going to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DriveState {
    /// Not in a run: before the match, in the pits, after the match.
    Parked = 1,
    /// Disabled, and about to go on: between autonomous and teleop.
    Hold = 2,
    Human = 3,
    Auto = 4,
    /// Driving itself in teleop. No topic of today says so.
    Fsd = 5,
    Test = 6,
    /// Disabled in the middle of a match that the field runs.
    Fault = 7,
    Estop = 8,
}

/// `/FMSInfo/FMSControlData`, which WPILib publishes by itself: HAL_ControlWord as an integer.
mod control_word {
    pub const ENABLED: i64 = 0x01;
    pub const TEST: i64 = 0x04;
    pub const ESTOP: i64 = 0x08;
    pub const FMS_ATTACHED: i64 = 0x10;
}

/// A teleop disable with this little time left is the end of the match.
const END_WINDOW_S: f64 = 2.0;
const HOLD_US: i64 = 30_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drive {
    /// `None` until there is robot data. While the link is down it stays what it was.
    pub state: Option<DriveState>,
    /// Blue-origin meters and radians; the last one that was valid.
    pub pose: Option<Pose>,
    pub pose_is_live: bool,
    pub is_red: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct DriveAdapter {
    drive: Drive,
    hold_since_us: Option<i64>,
    /// Whether the field system was there when the robot was last enabled, or has come since.
    has_field: Option<bool>,
}

impl DriveAdapter {
    /// `pose` is `None` while the robot does not know where it is.
    pub fn update(&mut self, m: &MatchModel, pose: Option<Pose>, now_us: i64) -> Drive {
        let link_ok = m.link_ok();
        self.drive.pose_is_live = link_ok && pose.is_some();
        if !link_ok {
            return self.drive;
        }
        self.drive.pose = pose.or(self.drive.pose);
        self.drive.is_red = m.is_red_alliance.or(self.drive.is_red);
        self.look_for_field(m.control_word);
        if let Some(state) = state(m, self.has_field, now_us) {
            let state = self.give_up_holding(state, now_us);
            self.drive.state = Some(state);
        }
        self.drive
    }

    /// Losing the field system in a match disables the robot, and that still is a fault. So a
    /// field that goes away counts until the robot is enabled without one.
    fn look_for_field(&mut self, control_word: Option<i64>) {
        if let Some(word) = control_word {
            let is_attached = word & control_word::FMS_ATTACHED != 0;
            let is_enabled = word & control_word::ENABLED != 0;
            let had_field = self.has_field == Some(true);
            self.has_field = Some(is_attached || (had_field && !is_enabled));
        }
    }

    fn give_up_holding(&mut self, state: DriveState, now_us: i64) -> DriveState {
        if state != DriveState::Hold {
            self.hold_since_us = None;
            return state;
        }
        let since = *self.hold_since_us.get_or_insert(now_us);
        if now_us - since >= HOLD_US {
            DriveState::Parked
        } else {
            state
        }
    }
}

/// `None` while part of what decides it has not arrived on this connection.
fn state(m: &MatchModel, has_field: Option<bool>, now_us: i64) -> Option<DriveState> {
    let has = |bit: i64| m.control_word.is_some_and(|word| word & bit != 0);
    if has(control_word::ESTOP) {
        return Some(DriveState::Estop);
    }
    let (enabled, autonomous) = (m.enabled?, m.autonomous?);
    if enabled {
        return Some(if has(control_word::TEST) {
            DriveState::Test
        } else if autonomous {
            DriveState::Auto
        } else {
            DriveState::Human
        });
    }
    // The robot leaves the phase where it was when it is disabled in a match, until its match
    // clock runs out. It starts that clock whenever teleop is enabled, so in practice as well.
    Some(match m.live_phase()? {
        Phase::PreMatch | Phase::PostMatch => DriveState::Parked,
        Phase::Autonomous => DriveState::Hold,
        _ if m.total_display(now_us) <= END_WINDOW_S => DriveState::Parked,
        _ if has_field? => DriveState::Fault,
        _ => DriveState::Parked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::match_model::CONTROL_KEY;
    use crate::request_state::Value;

    const S: i64 = 1_000_000;

    struct Robot {
        model: MatchModel,
        adapter: DriveAdapter,
        pose: Option<Pose>,
        now: i64,
        seq: i64,
    }

    impl Robot {
        fn connected() -> Self {
            let mut robot = Self {
                model: MatchModel::new(),
                adapter: DriveAdapter::default(),
                pose: None,
                now: 0,
                seq: 0,
            };
            robot.model.set_nt_ready(true, 0);
            robot.control(0x30);
            robot
        }

        fn says(&mut self, enabled: bool, auto: bool, phase: Phase, left: f64) -> Option<DriveState> {
            self.says_after(0.02, enabled, auto, phase, left)
        }

        fn says_after(
            &mut self,
            after: f64,
            enabled: bool,
            auto: bool,
            phase: Phase,
            left: f64,
        ) -> Option<DriveState> {
            self.now += (after * S as f64) as i64;
            self.seq += 1;
            for (key, value) in [
                ("seq", Value::Int(self.seq)),
                ("enabled", Value::Bool(enabled)),
                ("autonomous", Value::Bool(auto)),
                ("match_phase", phase.to_value()),
                ("total_time_remaining_s", Value::Double(left)),
            ] {
                self.model.ingest(key, &value, self.now);
            }
            self.update()
        }

        fn update(&mut self) -> Option<DriveState> {
            self.model.step(self.now);
            self.drive().state
        }

        fn drive(&mut self) -> Drive {
            self.adapter.update(&self.model, self.pose, self.now)
        }

        fn silence(&mut self, seconds: i64) -> Option<DriveState> {
            self.now += seconds * S;
            self.update()
        }

        fn control(&mut self, word: i64) {
            self.model.ingest(CONTROL_KEY, &Value::Int(word), self.now);
        }
    }

    #[test]
    fn a_match_from_start_to_end() {
        use DriveState::*;
        let mut r = Robot::connected();
        assert_eq!(r.says(false, false, Phase::PreMatch, 0.0), Some(Parked));
        assert_eq!(r.says(false, true, Phase::PreMatch, 0.0), Some(Parked));
        assert_eq!(r.says(true, true, Phase::Autonomous, 160.0), Some(Auto));
        assert_eq!(r.says(false, true, Phase::Autonomous, 140.0), Some(Hold));
        assert_eq!(r.says_after(0.5, false, false, Phase::Autonomous, 140.0), Some(Hold));
        assert_eq!(r.says(true, false, Phase::Transition, 140.0), Some(Human));
        assert_eq!(r.says(true, false, Phase::Shift3, 70.0), Some(Human));
        assert_eq!(r.says(false, false, Phase::Endgame, 0.4), Some(Parked));
        assert_eq!(r.says(false, false, Phase::PostMatch, 0.0), Some(Parked));
    }

    #[test]
    fn a_disable_in_teleop_is_a_fault_until_it_is_enabled_or_the_match_ends() {
        use DriveState::*;
        let mut r = Robot::connected();
        assert_eq!(r.says(true, false, Phase::Shift1, 120.0), Some(Human));
        assert_eq!(r.says(false, false, Phase::Shift1, 119.0), Some(Fault));
        for left in (3..119).rev() {
            assert_eq!(r.says_after(0.5, false, false, Phase::Shift1, left.into()), Some(Fault));
        }
        assert_eq!(r.says(true, false, Phase::Endgame, 20.0), Some(Human));
        assert_eq!(r.says(false, false, Phase::Endgame, 19.0), Some(Fault));
        assert_eq!(r.says(false, false, Phase::PostMatch, 0.0), Some(Parked));
    }

    #[test]
    fn a_disable_in_practice_parks_at_once() {
        use DriveState::*;
        let mut r = Robot::connected();
        for phase in [Phase::Transition, Phase::Shift1, Phase::Endgame] {
            r.control(0x21);
            assert_eq!(r.says(true, false, phase, 120.0), Some(Human));
            r.control(0x20);
            assert_eq!(r.says(false, false, phase, 119.0), Some(Parked));
        }
    }

    #[test]
    fn losing_the_field_system_in_a_match_is_a_fault() {
        use DriveState::*;
        let mut r = Robot::connected();
        r.control(0x31);
        assert_eq!(r.says(true, false, Phase::Shift1, 120.0), Some(Human));
        r.control(0x20);
        assert_eq!(r.update(), Some(Human), "the word came first");
        assert_eq!(r.says(false, false, Phase::Shift1, 119.0), Some(Fault));
        r.control(0x21);
        assert_eq!(r.says(true, false, Phase::Shift1, 110.0), Some(Human));
        r.control(0x20);
        assert_eq!(r.says(false, false, Phase::Shift1, 109.0), Some(Parked));
    }

    #[test]
    fn a_disable_waits_for_the_control_word() {
        let mut r = Robot::connected();
        r.model.set_nt_ready(false, 0);
        r.model.set_nt_ready(true, 0);
        assert_eq!(r.says(false, false, Phase::Shift1, 100.0), None);
        r.control(0x20);
        assert_eq!(r.update(), Some(DriveState::Parked));
    }

    #[test]
    fn autonomous_without_teleop_parks_in_the_end() {
        let mut r = Robot::connected();
        r.says(true, true, Phase::Autonomous, 150.0);
        let mut held = 0;
        while r.says_after(0.5, false, false, Phase::Autonomous, 140.0) == Some(DriveState::Hold) {
            held += 1;
        }
        assert_eq!(held, 60);
        assert_eq!(
            r.says(false, false, Phase::Autonomous, 140.0),
            Some(DriveState::Parked)
        );
        assert_eq!(
            r.says(true, false, Phase::Transition, 140.0),
            Some(DriveState::Human)
        );
        r.says(true, true, Phase::Autonomous, 150.0);
        assert_eq!(
            r.says(false, false, Phase::Autonomous, 140.0),
            Some(DriveState::Hold),
            "the next gap waits anew"
        );
    }

    #[test]
    fn missing_data_holds_everything() {
        let mut r = Robot::connected();
        assert_eq!(r.silence(5), None, "nothing has arrived yet");
        r.pose = Some(Pose::new(3.0, 2.0, 1.0));
        r.model.ingest("is_red_alliance", &Value::Bool(true), r.now);
        assert_eq!(
            r.says(true, false, Phase::Shift2, 90.0),
            Some(DriveState::Human)
        );
        assert!(r.drive().pose_is_live);

        assert_eq!(r.silence(3), Some(DriveState::Human), "stale");
        r.model.set_nt_ready(false, r.now);
        r.pose = None;
        assert_eq!(r.silence(60), Some(DriveState::Human), "disconnected");
        let held = r.drive();
        assert_eq!(held.pose, Some(Pose::new(3.0, 2.0, 1.0)));
        assert!(!held.pose_is_live);
        assert_eq!(held.is_red, Some(true));

        r.model.set_nt_ready(true, r.now);
        r.model.ingest("seq", &Value::Int(900), r.now);
        assert_eq!(r.update(), Some(DriveState::Human), "connected, but not told yet");
        r.model.ingest("enabled", &Value::Bool(false), r.now);
        r.model.ingest("autonomous", &Value::Bool(false), r.now);
        assert_eq!(r.update(), Some(DriveState::Human), "the phase is still the old one");
        assert_eq!(
            r.says(false, false, Phase::PostMatch, 0.0),
            Some(DriveState::Parked)
        );
    }

    #[test]
    fn a_dashboard_started_in_a_match_agrees_at_once() {
        let first = |enabled, auto, phase, left| Robot::connected().says(enabled, auto, phase, left);
        assert_eq!(first(true, false, Phase::Shift1, 100.0), Some(DriveState::Human));
        assert_eq!(first(false, false, Phase::Shift1, 100.0), Some(DriveState::Fault));
        assert_eq!(first(false, false, Phase::Autonomous, 140.0), Some(DriveState::Hold));
    }

    #[test]
    fn the_control_word_adds_estop_and_test() {
        let mut r = Robot::connected();
        r.control(0x21);
        assert_eq!(
            r.says(true, false, Phase::Shift1, 120.0),
            Some(DriveState::Human)
        );
        r.control(0x28);
        assert_eq!(
            r.says(false, false, Phase::Shift1, 119.0),
            Some(DriveState::Estop)
        );
        assert_eq!(
            r.says(false, false, Phase::PostMatch, 0.0),
            Some(DriveState::Estop),
            "until the robot restarts"
        );
        r.control(0x25);
        assert_eq!(
            r.says(true, false, Phase::PreMatch, 0.0),
            Some(DriveState::Test)
        );
        r.control(0x24);
        assert_eq!(
            r.says(false, false, Phase::PreMatch, 0.0),
            Some(DriveState::Parked)
        );
    }

    #[test]
    fn an_invalid_pose_keeps_the_last_place() {
        let mut r = Robot::connected();
        r.says(true, false, Phase::Shift1, 120.0);
        assert_eq!((r.drive().pose, r.drive().pose_is_live), (None, false));
        r.pose = Some(Pose::new(1.0, 2.0, 0.5));
        assert!(r.drive().pose_is_live);
        r.pose = None;
        let drive = r.drive();
        assert_eq!(drive.pose, Some(Pose::new(1.0, 2.0, 0.5)));
        assert!(!drive.pose_is_live);
    }
}
