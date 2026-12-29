use std::time::{Duration, Instant};

use gpui_kit::{SpringConfig, SpringState};

/// The time that animations go by.
pub fn now() -> Instant {
    #[cfg(test)]
    if let Some(at) = held::at() {
        return at;
    }
    Instant::now()
}

/// Lets a test step the time of the animations on its thread, whatever the speed of the machine.
#[cfg(test)]
pub mod held {
    use std::cell::Cell;

    use super::{Duration, Instant};

    thread_local!(static AT: Cell<Option<Instant>> = const { Cell::new(None) });

    /// Time stands still until this is dropped.
    pub struct Held(());

    impl Drop for Held {
        fn drop(&mut self) {
            AT.set(None);
        }
    }

    pub fn hold() -> Held {
        AT.set(Some(super::now()));
        Held(())
    }

    pub fn at() -> Option<Instant> {
        AT.get()
    }

    pub fn pass(ms: u64) {
        AT.set(at().map(|at| at + Duration::from_millis(ms)));
    }
}

pub type Easing = fn(f32) -> f32;

/// A value that animates toward a target. `play` restarts from an explicit
/// value like a CSS keyframe animation; `retarget` starts from wherever the
/// value is now like a CSS transition. Owners request animation frames while
/// `running` is true.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    easing: Easing,
}

impl Tween {
    pub fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: now(),
            duration: Duration::ZERO,
            easing: crate::theme::ease_css,
        }
    }

    pub fn with_easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    pub fn play(&mut self, from: f32, to: f32, seconds: f32) {
        self.from = from;
        self.to = to;
        self.start = now();
        self.duration = Duration::from_secs_f32(seconds.max(0.0));
    }

    pub fn retarget(&mut self, to: f32, seconds: f32) {
        if (to - self.to).abs() < f32::EPSILON && self.running() {
            return;
        }
        let now = self.value();
        self.play(now, to, seconds);
    }

    pub fn jump(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.duration = Duration::ZERO;
    }

    pub fn progress(&self) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        ((now() - self.start).as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0)
    }

    pub fn value(&self) -> f32 {
        let p = self.progress();
        if p >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * (self.easing)(p)
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn running(&self) -> bool {
        self.progress() < 1.0
    }
}

/// A value a spring pulls to its target, without overshooting it from a standstill. A new target
/// changes neither the value nor its speed.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    from: SpringState,
    to: f32,
    spring: SpringConfig,
    start: Instant,
    settles: Duration,
}

impl Spring {
    const NEAR: f32 = 0.002;

    pub fn new(value: f32) -> Self {
        Self {
            from: SpringState {
                position: value,
                velocity: 0.0,
            },
            to: value,
            spring: SpringConfig::new(1.0, 2.0, 1.0),
            start: now(),
            settles: Duration::ZERO,
        }
    }

    /// It is all but there after about this long.
    pub fn pull(&mut self, to: f32, seconds: f32) {
        self.from = self.state();
        self.to = to;
        self.start = now();
        let frequency = std::f32::consts::TAU / seconds;
        self.spring = SpringConfig::new(frequency * frequency, 2.0 * frequency, 1.0);
        self.settles = self.spring.settle_time(self.from, to, Self::NEAR);
    }

    fn state(&self) -> SpringState {
        if self.running() {
            self.spring
                .step(self.from, self.to, (now() - self.start).as_secs_f32())
        } else {
            SpringState {
                position: self.to,
                velocity: 0.0,
            }
        }
    }

    pub fn value(&self) -> f32 {
        self.state().position
    }

    pub fn running(&self) -> bool {
        (now() - self.start) < self.settles
    }
}
