use super::input::StatusBoard;
use super::report::{Levels, OutReport, Ttl, led_frame};
use crate::stick_led::{StickLeds, device_rgb};

/// What the LEDs should show at one instant, for a backend to turn into reports.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub now_s: f64,
    /// The robot is enabled: driving input comes first.
    pub enabled: bool,
    pub estop: bool,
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

pub const ANIMATION_PERIOD_S: f64 = 1.0 / 30.0;
pub const REFRESH_S: f64 = 0.5;
/// While enabled, changes closer together than this wait, so a flapping state cannot flood the
/// stick. E-stop never waits.
pub const ENABLED_MIN_GAP_S: f64 = 0.1;
pub const TTL: Ttl = Ttl::Ms2000;

/// Interfaces 3 and 4 (kernel 5): whole frames as three LED_SET reports. On kernel 5 each frame
/// costs the stick about one joystick input report, so while the robot is enabled only the still
/// look is sent, on a change and every 500 ms; otherwise the animation runs at 30 Hz.
#[derive(Debug, Default)]
pub struct LedSetFrames {
    last: Option<(f64, Levels)>,
    next_slot: f64,
    estop: bool,
}

impl LedBackend for LedSetFrames {
    fn tick(&mut self, scene: &Scene) -> Vec<OutReport> {
        let now = scene.now_s;
        let leds = if scene.enabled {
            scene.still
        } else {
            scene.animated
        };
        let levels: Levels = leds.map(device_rgb);
        let estop_began = scene.estop && !self.estop;
        self.estop = scene.estop;
        let due = match &self.last {
            None => true,
            Some((at, sent)) => {
                let changed = levels != *sent;
                let may_change = if scene.enabled {
                    now - at >= ENABLED_MIN_GAP_S
                } else {
                    now >= self.next_slot
                };
                estop_began || now - at >= REFRESH_S || (changed && may_change)
            }
        };
        if !due {
            return Vec::new();
        }
        self.next_slot = if self.last.is_some() && now - self.next_slot < ANIMATION_PERIOD_S {
            self.next_slot + ANIMATION_PERIOD_S
        } else {
            now + ANIMATION_PERIOD_S
        };
        self.last = Some((now, levels));
        led_frame(&levels, TTL).to_vec()
    }

    fn reset(&mut self) {
        *self = LedSetFrames::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick_led::{LED_COUNT, Rgb};

    struct Run {
        backend: LedSetFrames,
        sends: Vec<f64>,
    }

    impl Run {
        fn new() -> Self {
            Run {
                backend: LedSetFrames::default(),
                sends: Vec::new(),
            }
        }

        fn at(&mut self, t: f64, enabled: bool, estop: bool, animated: Rgb, still: Rgb) {
            let (a, s) = ([animated; LED_COUNT], [still; LED_COUNT]);
            let reports = self.backend.tick(&Scene {
                now_s: t,
                enabled,
                estop,
                animated: &a,
                still: &s,
            });
            if !reports.is_empty() {
                assert_eq!(reports.len(), 3);
                self.sends.push(t);
            }
        }
    }

    fn moving(t: f64) -> Rgb {
        Rgb::new((t * 0.37).fract() as f32, 0.2, 0.0)
    }

    fn ticks(from: f64, to: f64) -> impl Iterator<Item = f64> {
        let step = 0.004;
        (0..((to - from) / step).round() as i64).map(move |i| from + i as f64 * step)
    }

    #[test]
    fn disabled_animates_at_30_hz() {
        let mut r = Run::new();
        for t in ticks(0.0, 2.0) {
            r.at(t, false, false, moving(t), Rgb::BLACK);
        }
        let n = r.sends.len();
        assert!((58..=61).contains(&n), "{n} frames in 2 s");
        for w in r.sends.windows(2) {
            assert!(w[1] - w[0] >= ANIMATION_PERIOD_S - 0.004 - 1e-6, "{w:?}");
        }
    }

    #[test]
    fn disabled_and_unchanging_sends_only_the_refresh() {
        let mut r = Run::new();
        for t in ticks(0.0, 2.0) {
            r.at(t, false, false, Rgb::BLACK, Rgb::BLACK);
        }
        assert_eq!(r.sends.len(), 4, "{:?}", r.sends);
    }

    #[test]
    fn enabled_sends_the_still_look_on_change_and_every_500_ms() {
        let green = Rgb::new(0.0, 1.0, 0.0);
        let blue = Rgb::new(0.0, 0.0, 1.0);
        let mut r = Run::new();
        for t in ticks(0.0, 3.0) {
            let still = if t < 1.2 { green } else { blue };
            r.at(t, true, false, moving(t), still);
        }
        let expected = [0.0, 0.5, 1.0, 1.2, 1.7, 2.2, 2.7];
        assert_eq!(r.sends.len(), expected.len(), "{:?}", r.sends);
        for (got, want) in r.sends.iter().zip(expected) {
            assert!((got - want).abs() < 0.005, "{:?}", r.sends);
        }
        let per_s = r.sends.len() as f64 / 3.0;
        assert!(per_s <= 3.0);
    }

    #[test]
    fn a_flapping_state_while_enabled_is_held_to_10_frames_a_second() {
        let mut r = Run::new();
        for (n, t) in ticks(0.0, 1.0).enumerate() {
            let still = if n % 2 == 0 { Rgb::WHITE } else { Rgb::BLACK };
            r.at(t, true, false, Rgb::BLACK, still);
        }
        assert!(r.sends.len() <= 11, "{}", r.sends.len());
    }

    #[test]
    fn estop_sends_at_once() {
        let red = Rgb::new(1.0, 0.0, 0.0);
        for enabled in [false, true] {
            let mut r = Run::new();
            r.at(0.0, enabled, false, Rgb::BLACK, Rgb::BLACK);
            r.at(0.004, enabled, true, red, red);
            assert_eq!(r.sends, [0.0, 0.004], "enabled {enabled}");
        }
    }

    #[test]
    fn a_reset_sends_the_next_scene() {
        let mut r = Run::new();
        r.at(0.0, true, false, Rgb::BLACK, Rgb::BLACK);
        r.at(0.1, true, false, Rgb::BLACK, Rgb::BLACK);
        r.backend.reset();
        r.at(0.2, true, false, Rgb::BLACK, Rgb::BLACK);
        assert_eq!(r.sends, [0.0, 0.2]);
    }

    #[test]
    fn interfaces_3_and_up_have_a_backend() {
        assert!(backend_for(2).is_none());
        assert!(backend_for(3).is_some() && backend_for(4).is_some() && backend_for(5).is_some());
    }
}
