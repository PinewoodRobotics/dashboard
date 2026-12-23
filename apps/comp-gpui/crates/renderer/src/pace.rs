//! Keeps a view's frames in step with the host's paints. The renderer's clock is not the display's:
//! left alone, the two drift against each other, and while frames land close to a paint they
//! alternately miss it, which shows the previous frame twice, and double up, which drops one.

use std::time::Duration;

use protocol::Painted;

/// How long before the paint a frame should be ready: enough for one that runs late, and no more,
/// since it is this much older once it is painted.
pub const READY_AHEAD_US: f64 = 4_200.0;
const GAIN: f64 = 0.05;
/// Critically damped with `GAIN`.
const RATE_GAIN: f64 = GAIN * GAIN / 4.0;
/// The most one frame is moved, which keeps the steps of the motion even.
const MAX_STEP_US: f64 = 500.0;

#[derive(Debug, Default)]
pub struct PaintLock {
    shift_us: f64,
    /// The share of a period by which the display's own is longer. Its rate is only known in whole
    /// hertz, and Windows rounds that down: 59.94 Hz is 59.
    longer: f64,
}

fn ready_ahead_us(grid_us: f64) -> f64 {
    READY_AHEAD_US.min(grid_us / 2.0)
}

impl PaintLock {
    /// `period` is the view's own frame interval. A frame was painted at the first paint after it
    /// was ready, and no later than one frame interval after it, when the next one replaced it.
    pub fn painted(&mut self, painted: Painted, period: Duration) {
        let period_us = period.as_secs_f64() * 1e6;
        let grid_us = painted
            .refresh_us
            .map_or(period_us, |refresh| period_us.min(refresh as f64));
        let waited_us = (painted.waited_us as f64).min(grid_us);
        let mut early_us = waited_us - ready_ahead_us(grid_us);
        // It just missed the paint before this one.
        if early_us > grid_us / 2.0 {
            early_us -= grid_us;
        }
        self.shift_us = (self.shift_us + early_us * GAIN).clamp(-grid_us, grid_us);
        let one_hertz = painted.refresh_us.map_or(period_us, |us| us as f64) / 1e6;
        self.longer = (self.longer + early_us * RATE_GAIN / period_us).clamp(-one_hertz, one_hertz);
    }

    /// How much later than one period after the last the next frame is due; negative for earlier.
    pub fn next_step_us(&mut self, period: Duration) -> f64 {
        self.shift_us += self.longer * period.as_secs_f64() * 1e6;
        let step = self.shift_us.clamp(-MAX_STEP_US, MAX_STEP_US);
        self.shift_us -= step;
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Duration = Duration::from_micros(8_333);

    /// Each paint shows, and acks, the newest frame ready before it.
    struct Sim {
        lock: PaintLock,
        refresh_us: f64,
        reported_us: u64,
        tick_us: f64,
        work_us: f64,
    }

    impl Sim {
        fn new(phase_us: f64, refresh_us: f64, reported_us: u64) -> Self {
            Self {
                lock: PaintLock::default(),
                refresh_us,
                reported_us,
                tick_us: phase_us,
                work_us: 6_000.0,
            }
        }

        /// How long each of the painted `frames` waited.
        fn waits(&mut self, frames: usize) -> Vec<f64> {
            let period = PERIOD.max(Duration::from_micros(self.reported_us));
            let mut pending: Option<(f64, f64)> = None;
            let mut waits = Vec::new();
            while waits.len() < frames {
                let ready = self.tick_us + self.work_us;
                let paint = (ready / self.refresh_us).ceil() * self.refresh_us;
                if let Some((before, before_paint)) = pending
                    && before_paint < paint
                {
                    let waited = before_paint - before;
                    waits.push(waited);
                    self.lock.painted(
                        Painted {
                            waited_us: waited as u64,
                            refresh_us: Some(self.reported_us),
                        },
                        period,
                    );
                }
                pending = Some((ready, paint));
                self.tick_us += period.as_secs_f64() * 1e6 + self.lock.next_step_us(period);
            }
            waits
        }

        fn settles(&mut self) {
            let waits = self.waits(600);
            let wanted = ready_ahead_us(self.refresh_us);
            for waited in &waits[500..] {
                assert!((waited - wanted).abs() < 200.0, "{waited}, not {wanted}");
            }
        }
    }

    #[test]
    fn frames_are_ready_just_ahead_of_the_paint_from_any_phase() {
        for step in 0..16 {
            let phase = f64::from(step) * 1_000.0;
            Sim::new(phase, 8_333.0, 8_333).settles();
            Sim::new(phase, 16_667.0, 16_667).settles();
        }
    }

    #[test]
    fn a_rate_known_only_in_whole_hertz_does_not_hold_frames_off_their_place() {
        for (refresh_hz, reported_hz) in
            [(59.94, 59.0), (59.94, 60.0), (59.0, 59.0), (119.88, 119.0)]
        {
            Sim::new(3_000.0, 1e6 / refresh_hz, (1e6 / reported_hz) as u64).settles();
        }
    }

    #[test]
    fn a_display_reported_too_slow_still_gets_a_frame_for_every_paint() {
        let mut sim = Sim::new(3_000.0, 1e6 / 59.94, 1_000_000 / 59);
        sim.waits(600);
        let from_us = sim.tick_us;
        sim.waits(600);
        let frames = (sim.tick_us - from_us) / sim.refresh_us;
        assert!((frames - 600.0).abs() <= 1.0, "{frames}");
    }

    #[test]
    fn no_step_moves_a_frame_by_more_than_half_a_millisecond() {
        let mut lock = PaintLock::default();
        for _ in 0..10 {
            lock.painted(
                Painted {
                    waited_us: 0,
                    refresh_us: None,
                },
                PERIOD,
            );
        }
        let wanted = lock.shift_us + 10.0 * lock.longer * PERIOD.as_secs_f64() * 1e6;
        let steps: Vec<f64> = (0..10).map(|_| lock.next_step_us(PERIOD)).collect();
        assert!(
            steps.iter().all(|step| (-500.0..=0.0).contains(step)),
            "{steps:?}"
        );
        let moved: f64 = steps.iter().sum();
        assert!((moved - wanted).abs() < 1.0, "{moved}, not {wanted}");
    }
}
