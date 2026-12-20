//! One robot-published countdown (seconds remaining) shown at frame rate.
//! - Every received update re-anchors (ntcore drops repeated identical values,
//!   so "no update" can mean "value unchanged").
//! - Between updates it counts down locally, however long that takes, so it neither stops in a
//!   short gap nor jumps when the link is declared lost.
//! - Once seq has advanced [`HOLD_AFTER_SEQ`] times without a new value, the
//!   robot is holding it (pre/post match, disabled gap): show it exactly.

pub const HOLD_AFTER_SEQ: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Countdown {
    pub value: f64,
    pub has_value: bool,
    pub anchor_us: i64,
    pub seq_since_anchor: u32,
}

impl Countdown {
    pub fn update(&mut self, v: f64, now_us: i64) {
        self.value = v;
        self.has_value = true;
        self.anchor_us = now_us;
        self.seq_since_anchor = 0;
    }

    pub fn on_seq(&mut self) {
        if self.has_value {
            self.seq_since_anchor += 1;
        }
    }

    pub fn is_held(&self) -> bool {
        self.seq_since_anchor >= HOLD_AFTER_SEQ
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn display(&self, now_us: i64) -> f64 {
        if !self.has_value {
            return 0.0;
        }
        let elapsed = if self.is_held() {
            0.0
        } else {
            ((now_us - self.anchor_us) as f64 / 1e6).max(0.0)
        };
        (self.value - elapsed).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1000;

    fn near(a: f64, b: f64, tol: f64, what: &str) {
        assert!((a - b).abs() <= tol, "{what}: {a} vs {b}");
    }

    #[test]
    fn counts_down_from_the_last_update() {
        let mut c = Countdown::default();
        assert_eq!(c.display(0), 0.0, "no value yet");
        c.update(100.0, 1_000_000);
        near(c.display(1_000_000), 100.0, 1e-9, "anchor");
        near(
            c.display(1_000_000 + 30 * MS),
            99.97,
            1e-9,
            "counts down between updates",
        );
        near(
            c.display(1_000_000 + 500 * MS),
            99.5,
            1e-9,
            "and through a gap",
        );
        c.update(99.5, 1_500_000);
        near(
            c.display(1_500_000 + 10 * MS),
            99.49,
            1e-9,
            "re-anchors on every update",
        );
        c.update(99.5, 1_520_000);
        near(
            c.display(1_520_000),
            99.5,
            1e-9,
            "an identical value re-anchors too",
        );
    }

    #[test]
    fn exact_hold_when_value_static_while_seq_advances() {
        let mut c = Countdown::default();
        c.update(140.0, 0);
        let mut t = 0;
        for i in 0..100 {
            t += 20 * MS;
            c.on_seq();
            let want = if i >= 1 { 140.0 } else { 139.98 };
            near(
                c.display(t),
                want,
                1e-9,
                &format!("held value at {} ms", t / MS),
            );
        }
        assert!(c.is_held());
        c.update(139.98, t + 5 * MS);
        assert!(!c.is_held(), "a new value ends the hold");
        near(c.display(t + 15 * MS), 139.97, 1e-9, "after hold");
    }
}
