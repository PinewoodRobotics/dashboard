//! Keeps a view's frames in step with the host's paints. The renderer's clock is not the display's:
//! left alone, the two drift against each other, and while frames land close to a paint they
//! alternately miss it, which shows the previous frame twice, and double up, which drops one.

use std::time::Duration;

use protocol::Painted;

/// How long before the paint a frame should be ready, as a share of the time between paints. Halfway
/// is as far as it can be from both ways to fail: a frame that runs late misses its paint, and a
/// paint that runs late takes the frame meant for the next one.
const READY_AHEAD: f64 = 0.5;
const GAIN: f64 = 0.05;
/// The most one frame is moved, which keeps the steps of the motion even.
const MAX_STEP_US: f64 = 500.0;

#[derive(Debug, Default)]
pub struct PaintLock {
    shift_us: f64,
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
        self.shift_us += (waited_us - READY_AHEAD * grid_us) * GAIN;
        self.shift_us = self.shift_us.clamp(-grid_us, grid_us);
    }

    /// How much later than one period after the last the next frame is due; negative for earlier.
    pub fn next_step_us(&mut self) -> f64 {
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
        tick_us: f64,
        work_us: f64,
    }

    impl Sim {
        fn new(phase_us: f64, refresh_us: f64, work_us: f64) -> Self {
            Self {
                lock: PaintLock::default(),
                refresh_us,
                tick_us: phase_us,
                work_us,
            }
        }

        fn waited_after(&mut self, frames: usize) -> f64 {
            let mut pending: Option<(f64, f64)> = None;
            let mut painted = 0;
            loop {
                let ready = self.tick_us + self.work_us;
                let paint = (ready / self.refresh_us).ceil() * self.refresh_us;
                if let Some((before, before_paint)) = pending
                    && before_paint < paint
                {
                    let waited = before_paint - before;
                    painted += 1;
                    if painted == frames {
                        return waited;
                    }
                    self.lock.painted(
                        Painted {
                            waited_us: waited as u64,
                            refresh_us: Some(self.refresh_us as u64),
                        },
                        PERIOD,
                    );
                }
                pending = Some((ready, paint));
                self.tick_us += PERIOD.as_secs_f64() * 1e6 + self.lock.next_step_us();
            }
        }
    }

    #[test]
    fn frames_settle_halfway_between_paints_from_any_phase() {
        for phase in [0.0, 1_000.0, 2_500.0, 4_000.0, 6_000.0, 8_000.0] {
            let waited = Sim::new(phase, 8_333.0, 6_000.0).waited_after(400);
            assert!(
                (waited - READY_AHEAD * 8_333.0).abs() < 200.0,
                "{phase}: {waited}"
            );
        }
    }

    #[test]
    fn on_a_slower_display_the_newest_frame_before_each_paint_settles() {
        let waited = Sim::new(3_000.0, 16_667.0, 6_000.0).waited_after(400);
        assert!((waited - READY_AHEAD * 8_333.0).abs() < 200.0, "{waited}");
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
        let steps: Vec<f64> = (0..10).map(|_| lock.next_step_us()).collect();
        assert!(
            steps.iter().all(|step| (-500.0..=0.0).contains(step)),
            "{steps:?}"
        );
        let moved: f64 = steps.iter().sum();
        assert!(
            (moved + 10.0 * READY_AHEAD * 8_333.0 * GAIN).abs() < 1.0,
            "{moved}"
        );
    }
}
