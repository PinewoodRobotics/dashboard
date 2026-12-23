use super::input::StatusBoard;
use super::report::{Levels, OutReport, Ttl, led_frame};
use crate::dash::DriveState;
use crate::stick_led::{StickLeds, StickPhase, device_rgb};

/// What the LEDs should show at one instant, for a backend to turn into reports.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub now_s: f64,
    /// The robot is enabled: driving input comes first.
    pub enabled: bool,
    pub drive: Option<DriveState>,
    pub phase: StickPhase,
    pub animated: &'a StickLeds,
    /// The same state settled and still, a function of `drive` and `phase` alone, for backends
    /// that send only changes.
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
    /// Every frame is sent again this often, well inside the TTL. While the robot is enabled this
    /// is the only send that is not a change of state.
    pub const REFRESH_S: f64 = 0.5;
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
    /// Enabled, in every drive: the settled look on a change of state and every refresh, so the
    /// LED traffic costs the driver's input almost nothing.
    Still,
}

impl Pacing {
    pub fn of(enabled: bool) -> Pacing {
        if enabled {
            Pacing::Still
        } else {
            Pacing::Animate {
                hz: rates::NOT_ENABLED_HZ,
            }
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
    state: Option<(Option<DriveState>, bool, StickPhase)>,
    next_slot: f64,
}

impl LedBackend for LedSetFrames {
    fn tick(&mut self, scene: &Scene) -> Vec<OutReport> {
        let now = scene.now_s;
        let pacing = Pacing::of(scene.enabled);
        let leds = match pacing {
            Pacing::Still => scene.still,
            Pacing::Animate { .. } => scene.animated,
        };
        let levels: Levels = leds.map(device_rgb);
        let state = (scene.drive, scene.enabled, scene.phase);
        let state_changed = self.state.replace(state) != Some(state);
        let due = match &self.last_sent {
            None => true,
            Some((at, sent)) => {
                let refresh = now - at >= rates::REFRESH_S;
                match pacing {
                    Pacing::Still => refresh || (state_changed && levels != *sent),
                    Pacing::Animate { .. } => {
                        refresh || state_changed || (levels != *sent && now >= self.next_slot)
                    }
                }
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
    use crate::dash::Link;
    use crate::stick_led::color::srgb_to_linear;
    use crate::stick_led::{
        LED_COUNT, Rgb, RobotMotion, StickControls, StickInput, StickLedEngine, StickRole,
    };

    struct Run {
        backend: LedSetFrames,
        phase: StickPhase,
        sends: Vec<(f64, Levels)>,
    }

    impl Run {
        fn new() -> Self {
            Run {
                backend: LedSetFrames::default(),
                phase: StickPhase::Showing,
                sends: Vec::new(),
            }
        }

        fn at(&mut self, t: f64, drive: DriveState, enabled: bool, animated: Rgb, still: Rgb) {
            let (a, s) = ([animated; LED_COUNT], [still; LED_COUNT]);
            let reports = self.backend.tick(&Scene {
                now_s: t,
                enabled,
                drive: Some(drive),
                phase: self.phase,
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
    fn fsd_and_auto_send_only_the_still_look_every_500_ms() {
        for drive in [DriveState::Fsd, DriveState::Auto] {
            let mut r = Run::new();
            for t in ticks(0.0, 2.0) {
                r.at(t, drive, true, moving(t), green());
            }
            let times = r.times();
            assert_eq!(times.len(), 4, "{times:?}");
            for w in times.windows(2) {
                assert!(w[1] - w[0] >= rates::REFRESH_S - 1e-9, "{times:?}");
            }
            assert!(
                r.sends
                    .iter()
                    .all(|s| s.1 == [green(); LED_COUNT].map(device_rgb))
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
            phase: StickPhase::Showing,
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
                let drive = if t < 1.2 { from } else { DriveState::Human };
                if drive == DriveState::Human && switched.is_none() {
                    switched = Some(t);
                }
                r.at(
                    t,
                    drive,
                    true,
                    moving(t),
                    if t < 1.2 { Rgb::BLACK } else { green() },
                );
            }
            let at = switched.unwrap();
            let last_fsd = r.sends_between(0.0, at).last().copied().unwrap();
            assert!(
                at - last_fsd < rates::REFRESH_S,
                "the cut does not wait for the refresh"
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
    fn a_still_look_that_changes_within_a_state_waits_for_the_refresh() {
        let mut r = Run::new();
        for (n, t) in ticks(0.0, 2.0).enumerate() {
            let still = if n % 2 == 0 { Rgb::WHITE } else { Rgb::BLACK };
            r.at(t, DriveState::Human, true, Rgb::BLACK, still);
        }
        assert_eq!(r.sends.len(), 4, "{:?}", r.times());
    }

    #[test]
    fn a_change_of_phase_while_enabled_is_a_change_of_state() {
        let mut r = Run::new();
        r.at(0.0, DriveState::Human, true, Rgb::BLACK, green());
        r.phase = StickPhase::Waiting;
        r.at(0.1, DriveState::Human, true, Rgb::BLACK, Rgb::WHITE);
        r.phase = StickPhase::Booting;
        r.at(0.2, DriveState::Human, true, Rgb::BLACK, green());
        r.phase = StickPhase::Showing;
        r.at(0.3, DriveState::Human, true, Rgb::BLACK, green());
        assert_eq!(
            r.times(),
            [0.0, 0.1, 0.2],
            "an unchanged frame is not sent again"
        );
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
        assert_eq!(
            Pacing::of(false),
            Pacing::Animate {
                hz: rates::NOT_ENABLED_HZ
            }
        );
        assert_eq!(Pacing::of(true), Pacing::Still);
    }

    struct Stick {
        engine: StickLedEngine,
        backend: LedSetFrames,
        state: Option<(Option<DriveState>, bool, StickPhase)>,
        shown: Option<Levels>,
        ticks: Vec<Tick>,
    }

    #[derive(Debug)]
    struct Tick {
        t: f64,
        enabled: bool,
        changed: bool,
        sent: Option<Levels>,
        still: Levels,
        animated: Levels,
    }

    impl Stick {
        fn new() -> Self {
            Stick {
                engine: StickLedEngine::new(StickRole::Driving),
                backend: LedSetFrames::default(),
                state: None,
                shown: None,
                ticks: Vec::new(),
            }
        }

        fn at(&mut self, t: f64, link: Link, drive: DriveState) {
            let swing = (t * 0.9).sin() as f32;
            let animated = self.engine.tick(&StickInput {
                now_s: t,
                link,
                drive: Some(drive),
                is_red: Some(false),
                motion: Some(RobotMotion {
                    vx: 2.5 * swing,
                    vy: 1.5 * (t * 1.3).cos() as f32,
                    heading: (t * 1.7) as f32,
                    omega: 2.0 * swing,
                }),
                controls: StickControls {
                    axes: [swing, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    buttons: u32::from((t * 5.0) as i64 % 2 == 0),
                },
            });
            let still = self.engine.still();
            let enabled = drive.is_enabled();
            let phase = self.engine.phase();
            let state = (Some(drive), enabled, phase);
            let still_levels = still.map(device_rgb);
            let changed = self.state.replace(state) != Some(state)
                && self.shown.is_some_and(|s| s != still_levels);
            let reports = self.backend.tick(&Scene {
                now_s: t,
                enabled,
                drive: Some(drive),
                phase,
                animated: &animated,
                still: &still,
            });
            let sent = (!reports.is_empty()).then(|| shown(&reports));
            if sent.is_some() {
                self.shown = sent;
            }
            self.ticks.push(Tick {
                t,
                enabled,
                changed,
                sent,
                still: still_levels,
                animated: animated.map(device_rgb),
            });
        }

        fn run(&mut self, from: f64, to: f64, script: impl Fn(f64) -> (Link, DriveState)) {
            for t in ticks(from, to) {
                let (link, drive) = script(t);
                self.at(t, link, drive);
            }
        }
    }

    #[test]
    fn while_enabled_every_frame_is_a_change_of_state_or_a_refresh() {
        let mut s = Stick::new();
        s.run(0.0, 4.0, |_| (Link::Live, DriveState::Parked));
        let script = |t: f64| match t {
            t if t < 7.0 => (Link::Live, DriveState::Fsd),
            t if t < 7.3 => (Link::Live, DriveState::Auto),
            t if t < 9.0 => (Link::Live, DriveState::Fsd),
            t if t < 9.15 => (Link::Live, DriveState::Human),
            t if t < 11.0 => (Link::Live, DriveState::Fsd),
            t if t < 12.5 => (Link::NoLink, DriveState::Fsd),
            _ => (Link::Live, DriveState::Fsd),
        };
        s.run(4.0, 18.0, script);
        let enabled: Vec<&Tick> = s.ticks.iter().filter(|k| k.t >= 4.0).collect();
        assert!(enabled.iter().all(|k| k.enabled));
        assert!(
            enabled.iter().filter(|k| k.animated != k.still).count() > enabled.len() / 2,
            "the FSD animation was running"
        );
        let mut last_send = s
            .ticks
            .iter()
            .rev()
            .find(|k| k.t < 4.0 && k.sent.is_some())
            .unwrap()
            .t;
        let mut changes = 0;
        for k in &enabled {
            if k.changed {
                changes += 1;
                assert!(k.sent.is_some(), "a change of state at {} waited", k.t);
            }
            if let Some(sent) = k.sent {
                assert_eq!(sent, k.still, "only the still look goes out, at {}", k.t);
                if !k.changed {
                    assert!(
                        k.t - last_send >= rates::REFRESH_S - 1e-9,
                        "a frame at {} only {:.3} s after the last",
                        k.t,
                        k.t - last_send
                    );
                }
                last_send = k.t;
            }
        }
        assert_eq!(changes, 7, "changes of state");
        let windows = enabled.iter().map(|k| k.t).filter(|&a| a + 2.0 <= 18.0);
        for a in windows {
            let window: Vec<&&Tick> = enabled
                .iter()
                .filter(|k| (a..a + 2.0).contains(&k.t))
                .collect();
            let sent = window.iter().filter(|k| k.sent.is_some()).count();
            let changes = window.iter().filter(|k| k.changed).count();
            let refreshes = window
                .iter()
                .filter(|k| k.sent.is_some() && !k.changed)
                .count();
            assert_eq!(sent, changes + refreshes);
            assert!(
                refreshes <= 4,
                "{refreshes} refreshes in [{a}, {})",
                a + 2.0
            );
            if changes == 0 {
                assert!(sent >= 3, "{sent} frames in [{a}, {})", a + 2.0);
            }
        }
    }

    #[test]
    fn a_change_of_state_while_enabled_goes_out_on_its_tick() {
        for (from, to) in [
            (DriveState::Fsd, DriveState::Human),
            (DriveState::Fsd, DriveState::Auto),
            (DriveState::Human, DriveState::Fsd),
            (DriveState::Fsd, DriveState::Test),
        ] {
            let mut s = Stick::new();
            s.run(0.0, 6.0, |_| (Link::Live, from));
            let last = s.ticks.iter().rev().find(|k| k.sent.is_some()).unwrap().t;
            let at = last + 0.008;
            s.run(6.0, at, |_| (Link::Live, from));
            s.at(at, Link::Live, to);
            let k = s.ticks.last().unwrap();
            assert!(k.changed, "{from:?} -> {to:?}");
            assert_eq!(k.sent, Some(k.still), "{from:?} -> {to:?} sent at once");
        }
    }

    #[test]
    fn not_enabled_the_engine_animates_at_30_hz() {
        for drive in [DriveState::Hold, DriveState::Fault, DriveState::Estop] {
            let mut s = Stick::new();
            s.run(0.0, 4.0, |_| (Link::Live, drive));
            s.run(4.0, 6.0, |_| (Link::Live, drive));
            let sent: Vec<&Tick> = s
                .ticks
                .iter()
                .filter(|k| k.t >= 4.0 && k.sent.is_some())
                .collect();
            let times: Vec<f64> = sent.iter().map(|k| k.t).collect();
            assert_rate(&times, 2.0, rates::NOT_ENABLED_HZ);
            assert!(sent.iter().all(|k| k.sent == Some(k.animated)), "{drive:?}");
            assert!(
                sent.windows(2).filter(|w| w[0].sent != w[1].sent).count() > 50,
                "{drive:?} moves"
            );
        }
    }

    #[test]
    fn interfaces_3_and_up_have_a_backend() {
        assert!(backend_for(2).is_none());
        assert!(backend_for(3).is_some() && backend_for(4).is_some() && backend_for(5).is_some());
    }
}
