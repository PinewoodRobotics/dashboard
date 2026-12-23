use super::input::StatusBoard;
use super::report::{Levels, OutReport, Ttl, led_frame};
use crate::dash::DriveState;
use crate::stick_led::{StickLeds, device_rgb};

/// What the LEDs should show at one instant, for a backend to turn into reports.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub now_s: f64,
    /// The robot is enabled: driving input comes first.
    pub enabled: bool,
    pub drive: Option<DriveState>,
    pub animated: &'a StickLeds,
    /// The same state settled and still, for backends that send only changes.
    pub still: &'a StickLeds,
}

/// Turns scenes into output reports for one interface version of the firmware. The session paces
/// the reports (at least 4 ms apart, newer frames replacing unsent ones) and owns detection,
/// watching and LED_RELEASE, so a backend only chooses what to send and when.
pub trait LedBackend: Send {
    /// The reports to send now, in order; empty when nothing is due.
    fn tick(&mut self, scene: &Scene) -> Vec<OutReport>;

    /// Called after every status page, for backends whose firmware acknowledges frames.
    fn status(&mut self, _board: &StatusBoard) {}

    /// The stick forgot what it showed (reclaimed, or the LEDs were given back): send afresh.
    fn reset(&mut self);
}

/// The backend for `interface_version`, `None` for firmware too old to drive.
pub fn backend_for(interface_version: u8) -> Option<Box<dyn LedBackend>> {
    (interface_version >= 3).then(|| Box::new(LedSetFrames::default()) as Box<dyn LedBackend>)
}

pub mod rates {
    /// Robot not enabled: nobody is driving, so the LEDs may cost input reports.
    pub const NOT_ENABLED_HZ: f64 = 30.0;
    /// Enabled in AUTO or FSD: the robot drives itself and the stick is only watched for a
    /// takeover.
    pub const SELF_DRIVING_HZ: f64 = 20.0;
    /// Every frame is sent again this often, well inside the TTL.
    pub const REFRESH_S: f64 = 0.5;
    /// A still look that changes without a change of state waits this long, so a flickering look
    /// cannot flood the stick. A change of state never waits.
    pub const STILL_MIN_GAP_S: f64 = 0.1;
    /// Animated frames keep to their slots despite tick jitter, but never come closer together
    /// than a period less this, even after a frame sent late by a refresh or a still stretch.
    pub const SLOT_SLACK_S: f64 = 0.004;
}

pub const TTL: Ttl = Ttl::Ms2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pacing {
    Animate {
        hz: f64,
    },
    /// The settled look, on a change of state and every refresh: a driver has the stick.
    Still,
}

impl Pacing {
    pub fn of(enabled: bool, drive: Option<DriveState>) -> Pacing {
        match (enabled, drive) {
            (false, _) => Pacing::Animate {
                hz: rates::NOT_ENABLED_HZ,
            },
            (true, Some(DriveState::Fsd | DriveState::Auto)) => Pacing::Animate {
                hz: rates::SELF_DRIVING_HZ,
            },
            (true, _) => Pacing::Still,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Pacing::Animate { hz } => format!("animating at {hz:.0} Hz"),
            Pacing::Still => format!(
                "the still look on change and every {:.0} ms",
                rates::REFRESH_S * 1e3
            ),
        }
    }
}

/// Interfaces 3 and 4 (kernel 5): whole frames as three LED_SET reports. On kernel 5 each frame
/// costs the stick about one joystick input report, so the rate follows [`Pacing`].
#[derive(Debug, Default)]
pub struct LedSetFrames {
    last_sent: Option<(f64, Levels)>,
    state: Option<(Option<DriveState>, bool)>,
    next_slot: f64,
}

impl LedBackend for LedSetFrames {
    fn tick(&mut self, scene: &Scene) -> Vec<OutReport> {
        let now = scene.now_s;
        let pacing = Pacing::of(scene.enabled, scene.drive);
        let leds = match pacing {
            Pacing::Still => scene.still,
            Pacing::Animate { .. } => scene.animated,
        };
        let levels: Levels = leds.map(device_rgb);
        let state = (scene.drive, scene.enabled);
        let state_changed = self.state.replace(state) != Some(state);
        let due = match &self.last_sent {
            None => true,
            Some((at, sent)) => {
                let may_change = match pacing {
                    Pacing::Still => now - at >= rates::STILL_MIN_GAP_S,
                    Pacing::Animate { .. } => now >= self.next_slot,
                };
                state_changed || now - at >= rates::REFRESH_S || (levels != *sent && may_change)
            }
        };
        if !due {
            return Vec::new();
        }
        if let Pacing::Animate { hz } = pacing {
            let period = 1.0 / hz;
            self.next_slot = if state_changed {
                now + period
            } else {
                (self.next_slot + period).max(now + period - rates::SLOT_SLACK_S)
            };
        }
        self.last_sent = Some((now, levels));
        led_frame(&levels, TTL).to_vec()
    }

    fn reset(&mut self) {
        *self = LedSetFrames::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick_led::color::srgb_to_linear;
    use crate::stick_led::{LED_COUNT, Rgb};

    struct Run {
        backend: LedSetFrames,
        sends: Vec<(f64, Levels)>,
    }

    impl Run {
        fn new() -> Self {
            Run {
                backend: LedSetFrames::default(),
                sends: Vec::new(),
            }
        }

        fn at(&mut self, t: f64, drive: DriveState, enabled: bool, animated: Rgb, still: Rgb) {
            let (a, s) = ([animated; LED_COUNT], [still; LED_COUNT]);
            let reports = self.backend.tick(&Scene {
                now_s: t,
                enabled,
                drive: Some(drive),
                animated: &a,
                still: &s,
            });
            if !reports.is_empty() {
                assert_eq!(reports.len(), 3);
                self.sends.push((t, shown(&reports)));
            }
        }

        fn times(&self) -> Vec<f64> {
            self.sends.iter().map(|s| s.0).collect()
        }

        fn sends_between(&self, from: f64, to: f64) -> Vec<f64> {
            self.times()
                .into_iter()
                .filter(|t| (from..to).contains(t))
                .collect()
        }
    }

    fn shown(reports: &[OutReport]) -> Levels {
        let mut levels: Levels = [[0; 3]; LED_COUNT];
        for r in reports {
            let (start, count) = (usize::from(r[3] & 0x1F), usize::from(r[4] & 0x0F));
            for i in 0..count {
                levels[start + i].copy_from_slice(&r[5 + 3 * i..8 + 3 * i]);
            }
        }
        levels
    }

    fn moving(t: f64) -> Rgb {
        Rgb::new(
            0.0,
            0.2,
            srgb_to_linear((t * 1.3).fract() as f32 * 0.8 + 0.1),
        )
    }

    fn green() -> Rgb {
        Rgb::new(0.0, 1.0, 0.0)
    }

    fn ticks(from: f64, to: f64) -> impl Iterator<Item = f64> {
        let step = 0.004;
        (0..((to - from) / step).round() as i64).map(move |i| from + i as f64 * step)
    }

    fn assert_rate(times: &[f64], seconds: f64, hz: f64) {
        let n = times.len() as f64;
        assert!(
            (n - seconds * hz).abs() <= 2.0,
            "{n} frames in {seconds} s, want {hz} Hz"
        );
        for w in times.windows(2) {
            assert!(w[1] - w[0] >= 1.0 / hz - 0.004 - 1e-6, "{w:?}");
        }
    }

    #[test]
    fn not_enabled_animates_at_30_hz() {
        for drive in [
            DriveState::Parked,
            DriveState::Hold,
            DriveState::Fault,
            DriveState::Estop,
        ] {
            let mut r = Run::new();
            for t in ticks(0.0, 2.0) {
                r.at(t, drive, false, moving(t), Rgb::BLACK);
            }
            assert_rate(&r.times(), 2.0, rates::NOT_ENABLED_HZ);
        }
    }

    #[test]
    fn fsd_and_auto_animate_at_20_hz() {
        for drive in [DriveState::Fsd, DriveState::Auto] {
            let mut r = Run::new();
            for t in ticks(0.0, 2.0) {
                r.at(t, drive, true, moving(t), Rgb::BLACK);
            }
            assert_rate(&r.times(), 2.0, rates::SELF_DRIVING_HZ);
            assert!(
                r.sends.iter().all(|s| s.1 != [[0; 3]; LED_COUNT]),
                "animated, not still"
            );
        }
    }

    #[test]
    fn the_hud_green_goes_out_at_the_host_tools_levels() {
        let green = Rgb::from_srgb_hex(0x55E600);
        let mut r = Run::new();
        r.at(0.0, DriveState::Human, true, green, green);
        assert_eq!(r.sends[0].1, [[33, 89, 0]; LED_COUNT]);
    }

    #[test]
    fn a_red_that_converts_to_level_1_never_reaches_byte_32() {
        use crate::flightstick::report::{ALIASED_BYTE, aliases_input_report};
        let faint_red = Rgb::from_srgb_hex(0x030000);
        assert_eq!(device_rgb(faint_red), [1, 0, 0]);
        let leds = [faint_red; LED_COUNT];
        let reports = LedSetFrames::default().tick(&Scene {
            now_s: 0.0,
            enabled: false,
            drive: Some(DriveState::Parked),
            animated: &leds,
            still: &leds,
        });
        assert_eq!(reports.len(), 3);
        assert!(reports.iter().all(|r| !aliases_input_report(r)));
        assert_eq!([reports[0][ALIASED_BYTE], reports[1][ALIASED_BYTE]], [0, 0]);
        let levels = shown(&reports);
        assert_eq!([levels[9], levels[20]], [[0, 0, 0]; 2]);
        assert!(
            levels
                .iter()
                .enumerate()
                .all(|(i, &l)| i == 9 || i == 20 || l == [1, 0, 0])
        );
    }

    #[test]
    fn an_unchanging_animation_sends_only_the_refresh() {
        let mut r = Run::new();
        for t in ticks(0.0, 2.0) {
            r.at(t, DriveState::Parked, false, Rgb::BLACK, Rgb::BLACK);
        }
        assert_eq!(r.sends.len(), 4, "{:?}", r.times());
    }

    #[test]
    fn entering_human_cuts_to_the_still_green_on_the_same_tick() {
        for from in [DriveState::Fsd, DriveState::Auto] {
            let mut r = Run::new();
            let mut switched = None;
            for t in ticks(0.0, 3.0) {
                let drive = if t < 1.0 { from } else { DriveState::Human };
                if drive == DriveState::Human && switched.is_none() {
                    switched = Some(t);
                }
                r.at(
                    t,
                    drive,
                    true,
                    moving(t),
                    if t < 1.0 { Rgb::BLACK } else { green() },
                );
            }
            let at = switched.unwrap();
            let last_fsd = r.sends_between(0.0, at).last().copied().unwrap();
            assert!(
                at - last_fsd < 1.0 / rates::SELF_DRIVING_HZ,
                "an FSD frame was just sent"
            );
            let cut = r.sends.iter().find(|s| s.0 >= at).unwrap();
            assert_eq!(cut.0, at, "sent on the tick the state changed");
            assert_eq!(cut.1, [green(); LED_COUNT].map(device_rgb));
            let human = r.sends_between(at, 3.0);
            let want: Vec<f64> = (0..4).map(|n| at + n as f64 * rates::REFRESH_S).collect();
            assert_eq!(human.len(), want.len(), "{human:?}");
            for (got, want) in human.iter().zip(want) {
                assert!((got - want).abs() < 0.005, "{human:?}");
            }
            assert!(
                r.sends.iter().filter(|s| s.0 >= at).all(|s| s.1 == cut.1),
                "stays still"
            );
        }
    }

    #[test]
    fn enabling_into_human_cuts_at_once_and_stays_still() {
        let mut r = Run::new();
        for t in ticks(0.0, 0.5) {
            r.at(t, DriveState::Parked, false, moving(t), Rgb::BLACK);
        }
        let before = r.sends.len();
        r.at(0.5, DriveState::Human, true, moving(0.5), green());
        assert_eq!(r.sends.len(), before + 1);
        assert_eq!(r.sends.last().unwrap().0, 0.5);
        for t in ticks(0.504, 2.5) {
            r.at(t, DriveState::Human, true, moving(t), green());
        }
        assert_eq!(r.sends_between(0.5, 2.5).len(), 4, "{:?}", r.times());
    }

    #[test]
    fn other_enabled_states_send_the_still_look_on_change_and_every_500_ms() {
        let blue = Rgb::new(0.0, 0.0, 1.0);
        let mut r = Run::new();
        for t in ticks(0.0, 3.0) {
            let (drive, still) = if t < 1.2 {
                (DriveState::Human, green())
            } else {
                (DriveState::Test, blue)
            };
            r.at(t, drive, true, moving(t), still);
        }
        let expected = [0.0, 0.5, 1.0, 1.2, 1.7, 2.2, 2.7];
        let times = r.times();
        assert_eq!(times.len(), expected.len(), "{times:?}");
        for (got, want) in times.iter().zip(expected) {
            assert!((got - want).abs() < 0.005, "{times:?}");
        }
    }

    #[test]
    fn a_flickering_still_look_is_held_to_10_frames_a_second() {
        let mut r = Run::new();
        for (n, t) in ticks(0.0, 1.0).enumerate() {
            let still = if n % 2 == 0 { Rgb::WHITE } else { Rgb::BLACK };
            r.at(t, DriveState::Human, true, Rgb::BLACK, still);
        }
        assert!(r.sends.len() <= 11, "{}", r.sends.len());
    }

    #[test]
    fn estop_sends_at_once() {
        let red = Rgb::new(1.0, 0.0, 0.0);
        for (drive, enabled) in [
            (DriveState::Parked, false),
            (DriveState::Human, true),
            (DriveState::Fsd, true),
        ] {
            let mut r = Run::new();
            r.at(0.0, drive, enabled, Rgb::BLACK, Rgb::BLACK);
            r.at(0.004, DriveState::Estop, false, red, red);
            assert_eq!(r.times(), [0.0, 0.004], "from {drive:?}");
        }
    }

    #[test]
    fn a_reset_sends_the_next_scene() {
        let mut r = Run::new();
        r.at(0.0, DriveState::Human, true, Rgb::BLACK, Rgb::BLACK);
        r.at(0.1, DriveState::Human, true, Rgb::BLACK, Rgb::BLACK);
        r.backend.reset();
        r.at(0.2, DriveState::Human, true, Rgb::BLACK, Rgb::BLACK);
        assert_eq!(r.times(), [0.0, 0.2]);
    }

    #[test]
    fn pacing_follows_the_policy() {
        let animate = |hz| Pacing::Animate { hz };
        for drive in DriveState::ALL {
            assert_eq!(
                Pacing::of(false, Some(drive)),
                animate(rates::NOT_ENABLED_HZ)
            );
        }
        assert_eq!(Pacing::of(false, None), animate(rates::NOT_ENABLED_HZ));
        assert_eq!(
            Pacing::of(true, Some(DriveState::Fsd)),
            animate(rates::SELF_DRIVING_HZ)
        );
        assert_eq!(
            Pacing::of(true, Some(DriveState::Auto)),
            animate(rates::SELF_DRIVING_HZ)
        );
        for drive in [DriveState::Human, DriveState::Test, DriveState::Fault] {
            assert_eq!(Pacing::of(true, Some(drive)), Pacing::Still);
        }
    }

    #[test]
    fn interfaces_3_and_up_have_a_backend() {
        assert!(backend_for(2).is_none());
        assert!(backend_for(3).is_some() && backend_for(4).is_some() && backend_for(5).is_some());
    }
}
