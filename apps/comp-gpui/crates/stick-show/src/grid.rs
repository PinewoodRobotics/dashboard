use crate::math::floor;
use crate::model::{Anchor, Grid};

impl Grid {
    fn segment(&self, after: impl Fn(&Anchor) -> bool) -> (Anchor, f64) {
        let anchors = &self.anchors;
        let first = anchors.first().copied().unwrap_or(Anchor { at: 0.0, beat: 0.0 });
        if anchors.len() < 2 {
            return (first, self.bpm / 60.0);
        }
        let next = anchors.iter().position(after).unwrap_or(anchors.len()).clamp(1, anchors.len() - 1);
        let (from, to) = (anchors[next - 1], anchors[next]);
        (from, (to.beat - from.beat) / (to.at - from.at))
    }

    /// The beat at a show time. Straight between anchors; outside them the nearest tempo goes on.
    pub fn beat_at(&self, seconds: f64) -> f64 {
        let (from, per_second) = self.segment(|a| a.at > seconds);
        from.beat + (seconds - from.at) * per_second
    }

    /// The show time of a beat.
    pub fn time_of_beat(&self, beat: f64) -> f64 {
        let (from, per_second) = self.segment(|a| a.beat > beat);
        from.at + (beat - from.beat) / per_second
    }

    /// Beats a second around a show time.
    pub fn tempo_at(&self, seconds: f64) -> f64 {
        self.segment(|a| a.at > seconds).1
    }

    /// Beat number within the bar, 0 for the first.
    pub fn beat_in_bar(&self, beat: f64) -> u32 {
        (floor(beat) as i64).rem_euclid(self.beats_per_bar.max(1) as i64) as u32
    }
}
