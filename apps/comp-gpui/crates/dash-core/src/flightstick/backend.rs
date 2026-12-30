use super::input::StatusBoard;
use super::report::{Levels, OutReport, Ttl, led_frame};
use crate::dash::DriveState;
use crate::stick_led::{StickLeds, device_rgb};

/// What the LEDs should show at one instant, for a backend to turn into reports.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub now_s: f64,
    /// The robot is enabled and its link is up: driving input comes first.
    pub enabled: bool,
    pub drive: Option<DriveState>,
    pub animated: &'a StickLeds,
    /// The same state without highlights: a change of state settling in, then the still look.
    pub still: &'a StickLeds,
    /// A change of state is still playing out in `still`.
    pub settling: bool,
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
    /// Enabled otherwise, while a change of state plays out: the firmware's 30 frames a second,
    /// for well under a second.
    pub const SETTLING_HZ: f64 = 30.0;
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
    /// The change of state without highlights, then [`Pacing::Still`].
    Settling {
        hz: f64,
    },
    /// The settled look, on a change of state and every refresh: a driver has the stick.
    Still,
}

impl Pacing {
    pub fn of(enabled: bool, drive: Option<DriveState>, settling: bool) -> Pacing {
        match (enabled, drive) {
            (false, _) => Pacing::Animate {
                hz: rates::NOT_ENABLED_HZ,
            },
            (true, Some(DriveState::Fsd | DriveState::Auto)) => Pacing::Animate {
                hz: rates::SELF_DRIVING_HZ,
            },
            (true, _) if settling => Pacing::Settling {
                hz: rates::SETTLING_HZ,
            },
            (true, _) => Pacing::Still,
        }
    }

    fn hz(self) -> Option<f64> {
        match self {
            Pacing::Animate { hz } | Pacing::Settling { hz } => Some(hz),
            Pacing::Still => None,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Pacing::Animate { hz } => format!("animating at {hz:.0} Hz"),
            Pacing::Settling { hz } => format!("the change of state at {hz:.0} Hz"),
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
    /// The last frame went out while settling, so the settled look that follows keeps to the slots
    /// instead of waiting out [`rates::STILL_MIN_GAP_S`].
    finishing: bool,
}

impl LedBackend for LedSetFrames {
    fn tick(&mut self, scene: &Scene) -> Vec<OutReport> {
        let now = scene.now_s;
        let pacing = Pacing::of(scene.enabled, scene.drive, scene.settling);
        let leds = match pacing {
            Pacing::Animate { .. } => scene.animated,
            Pacing::Settling { .. } | Pacing::Still => scene.still,
        };
        let levels: Levels = leds.map(device_rgb);
        let state = (scene.drive, scene.enabled);
        let state_changed = self.state.replace(state) != Some(state);
        let due = match &self.last_sent {
            None => true,
            Some((at, sent)) => {
                let may_change = match pacing.hz() {
                    None if !self.finishing => now - at >= rates::STILL_MIN_GAP_S,
                    _ => now >= self.next_slot,
                };
                now - at >= rates::REFRESH_S || (levels != *sent && (state_changed || may_change))
            }
        };
        if pacing == Pacing::Still && self.last_sent.as_ref().is_some_and(|l| l.1 == levels) {
            self.finishing = false;
        }
        if !due {
            return Vec::new();
        }
        self.finishing = matches!(pacing, Pacing::Settling { .. });
        if let Some(hz) = pacing.hz() {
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
    use crate::dash::Link;
    use crate::stick_led::color::srgb_to_linear;
    use crate::stick_led::tuning;
    use crate::stick_led::{
        LED_COUNT, Rgb, RobotMotion, StickControls, StickInput, StickLedEngine, StickPhase,
        StickRole,
    };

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
                settling: false,
            });
            if !reports.is_empty() {
                assert_eq!(reports.len(), 3);
                self.sends.push((t, shown(&reports)));
            }
        }

        fn times(&self) -> Vec<f64> {
            self.sends.iter().map(|s| s.0).collect()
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
            settling: false,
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

    struct Stick {
        engine: StickLedEngine,
        backend: LedSetFrames,
        sends: Vec<(f64, Levels)>,
    }

    impl Stick {
        fn new() -> Self {
            Stick {
                engine: StickLedEngine::new(StickRole::Driving),
                backend: LedSetFrames::default(),
                sends: Vec::new(),
            }
        }

        fn run(&mut self, from: f64, to: f64, script: impl Fn(f64) -> StickInput) {
            for t in ticks(from, to) {
                let input = script(t);
                let animated = self.engine.tick(&input);
                let still = self.engine.still();
                let reports = self.backend.tick(&Scene {
                    now_s: t,
                    enabled: input.drive.is_some_and(DriveState::is_enabled)
                        && self.engine.phase() != StickPhase::Waiting,
                    drive: input.drive,
                    animated: &animated,
                    still: &still,
                    settling: self.engine.settling(),
                });
                if !reports.is_empty() {
                    self.sends.push((t, shown(&reports)));
                }
            }
        }
    }

    fn feed(t: f64, link: Link, drive: DriveState, push: [f32; 2]) -> StickInput {
        let mut controls = StickControls::default();
        controls.axes[0] = push[0];
        controls.axes[1] = -push[1];
        controls.buttons = u32::from(push != [0.0; 2]);
        StickInput {
            now_s: t,
            link,
            drive: Some(drive),
            is_red: Some(false),
            motion: Some(RobotMotion {
                vx: 2.0,
                vy: 1.0,
                heading: 0.3,
                omega: 1.0,
            }),
            controls,
        }
    }

    fn assert_within_the_firmware_rates(sends: &[(f64, Levels)]) {
        for (n, &(t, _)) in sends.iter().enumerate() {
            let in_a_second = sends[n..].iter().take_while(|s| s.0 < t + 1.0).count();
            assert!(
                in_a_second <= 31,
                "{in_a_second} frames in the second from {t}"
            );
        }
        for w in sends.windows(3) {
            assert!(
                w[2].0 - w[0].0 >= 1.0 / 50.0,
                "{:?}",
                [w[0].0, w[1].0, w[2].0]
            );
        }
    }

    #[test]
    fn every_way_into_human_moves_from_its_own_tick_and_settles_green() {
        let green = [device_rgb(tuning::green().at_level(tuning::HUMAN_LEVEL)); LED_COUNT];
        let full = |l: &Levels| l.iter().filter(|&&c| c == green[0]).count();
        let ways: [(&str, DriveState, Link, [f32; 2], f64); 6] = [
            (
                "enable",
                DriveState::Parked,
                Link::Live,
                [0.0; 2],
                tuning::CIRCLE_S,
            ),
            (
                "after HOLD",
                DriveState::Hold,
                Link::Live,
                [0.0; 2],
                tuning::CIRCLE_S,
            ),
            (
                "takeover from FSD",
                DriveState::Fsd,
                Link::Live,
                [0.0, 0.6],
                tuning::CIRCLE_S,
            ),
            (
                "AUTO to TELEOP",
                DriveState::Auto,
                Link::Live,
                [0.0; 2],
                tuning::CIRCLE_S,
            ),
            (
                "leaving TEST",
                DriveState::Test,
                Link::Live,
                [0.0; 2],
                tuning::CIRCLE_S,
            ),
            (
                "link restored",
                DriveState::Human,
                Link::NoLink,
                [0.0; 2],
                tuning::BOOT_WHITE_DELAY_S + tuning::CIRCLE_S,
            ),
        ];
        for (name, before, link, push, lasts) in ways {
            let mut s = Stick::new();
            s.run(0.0, 4.0, |t| feed(t, link, before, [0.0; 2]));
            let old = s.sends.last().unwrap().1;
            let at = 4.0;
            s.run(at, at + 4.0, |t| {
                feed(t, Link::Live, DriveState::Human, push)
            });

            let after: Vec<_> = s.sends.iter().filter(|x| x.0 >= at).cloned().collect();
            assert_eq!(after[0].0, at, "{name}: sent on the tick it changed");
            assert_ne!(after[0].1, old, "{name}: the first frame already moves");
            assert!(full(&after[0].1) < LED_COUNT, "{name}: not a cut to green");

            let done = after.iter().position(|x| x.1 == green).unwrap();
            let took = after[done].0 - at;
            assert!(
                took <= lasts + 1.0 / rates::SETTLING_HZ,
                "{name}: took {took} s"
            );
            assert!(
                done as f64 >= took * rates::SETTLING_HZ * 0.85,
                "{name}: {done} frames in {took} s"
            );
            for w in after[..=done].windows(2) {
                assert_ne!(w[0].1, w[1].1, "{name}: a repeat at {}", w[1].0);
                assert!(
                    w[1].0 - w[0].0 >= 1.0 / rates::SETTLING_HZ - rates::SLOT_SLACK_S - 1e-9,
                    "{name}: {:?}",
                    [w[0].0, w[1].0]
                );
                assert!(full(&w[1].1) >= full(&w[0].1), "{name}: green only spreads");
            }
            assert!(
                after[done..].iter().all(|x| x.1 == green),
                "{name}: stays green"
            );
            for w in after[done..].windows(2) {
                assert!(
                    (w[1].0 - w[0].0 - rates::REFRESH_S).abs() < 0.005,
                    "{name}: only the refresh once settled, {:?}",
                    [w[0].0, w[1].0]
                );
            }
            assert_within_the_firmware_rates(&s.sends);
        }
    }

    #[test]
    fn a_takeover_mid_fsd_frame_keeps_to_the_rates() {
        for offset in [0.0, 0.004, 0.024, 0.048] {
            let mut s = Stick::new();
            s.run(0.0, 4.0 + offset, |t| {
                feed(t, Link::Live, DriveState::Fsd, [0.0; 2])
            });
            s.run(4.0 + offset, 6.0, |t| {
                feed(t, Link::Live, DriveState::Human, [0.4, 0.4])
            });
            assert_eq!(
                s.sends.iter().find(|x| x.0 >= 4.0 + offset).unwrap().0,
                4.0 + offset
            );
            assert_within_the_firmware_rates(&s.sends);
        }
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
    fn a_change_of_state_that_shows_the_same_frame_sends_nothing_new() {
        let mut r = Run::new();
        r.at(0.0, DriveState::Human, true, green(), green());
        r.at(0.1, DriveState::Human, false, green(), green());
        r.at(0.2, DriveState::Fsd, true, green(), green());
        r.at(0.5, DriveState::Fsd, true, green(), green());
        assert_eq!(r.times(), [0.0, 0.5]);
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
        for settling in [false, true] {
            for drive in DriveState::ALL {
                assert_eq!(
                    Pacing::of(false, Some(drive), settling),
                    animate(rates::NOT_ENABLED_HZ)
                );
            }
            assert_eq!(
                Pacing::of(false, None, settling),
                animate(rates::NOT_ENABLED_HZ)
            );
            for drive in [DriveState::Fsd, DriveState::Auto] {
                assert_eq!(
                    Pacing::of(true, Some(drive), settling),
                    animate(rates::SELF_DRIVING_HZ)
                );
            }
        }
        for drive in [DriveState::Human, DriveState::Test, DriveState::Fault] {
            assert_eq!(Pacing::of(true, Some(drive), false), Pacing::Still);
            assert_eq!(
                Pacing::of(true, Some(drive), true),
                Pacing::Settling {
                    hz: rates::SETTLING_HZ
                }
            );
        }
    }

    #[test]
    fn interfaces_3_and_up_have_a_backend() {
        assert!(backend_for(2).is_none());
        assert!(backend_for(3).is_some() && backend_for(4).is_some() && backend_for(5).is_some());
    }
}
