//! `--replay FILE`: a recorded `.wpilog` in place of the robot. The model is fed the recorded
//! values by their timestamps, on the log's own clock, which the controls play, pause, speed up
//! and move.

use std::sync::Arc;
use std::time::Instant;

use dash_core::dash::replay::Replay;
use dash_core::dash::{Clock, RobotView};
use dash_core::nt;

use crate::mock::{MockData, Scenario};

pub const SPEEDS: [f32; 4] = [0.25, 0.5, 1.0, 2.0];
pub const BACK_US: i64 = 5_000_000;

#[derive(Clone, Debug)]
pub struct ReplayState {
    pub log: Arc<Replay>,
    pub name: String,
    /// On the log's clock.
    pub at_us: i64,
    pub playing: bool,
    pub speed: f32,
    pub scrubbing: bool,
    /// Chimes sound only while the run plays forward at its own pace.
    pub audible: bool,
    ticked: Option<Instant>,
    moved: bool,
}

impl ReplayState {
    pub fn elapsed_s(&self) -> f64 {
        (self.at_us - self.log.start_us) as f64 / 1e6
    }

    pub fn duration_s(&self) -> f64 {
        self.log.duration_us() as f64 / 1e6
    }

    pub fn fraction(&self) -> f32 {
        let d = self.log.duration_us().max(1);
        ((self.at_us - self.log.start_us) as f64 / d as f64).clamp(0.0, 1.0) as f32
    }

    fn at_end(&self) -> bool {
        self.at_us >= self.log.end_us
    }
}

/// `m:ss.d`, or `h:mm:ss.d` from an hour.
pub fn time_text(s: f64) -> String {
    let tenths = (s.max(0.0) * 10.0).floor() as u64;
    let (t, secs) = (tenths % 10, tenths / 10);
    let (h, m, sec) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}.{t}")
    } else {
        format!("{m}:{sec:02}.{t}")
    }
}

pub fn speed_text(speed: f32) -> String {
    format!("{}x", speed)
}

impl MockData {
    pub fn replay(log: Arc<Replay>, name: String) -> Self {
        let mut data = MockData::new(Scenario::NoData);
        let start = log.start_us;
        data.clock = Clock::frozen(start);
        data.dash = log.model_at(start);
        data.drive = RobotView::default();
        data.nt = nt::Diagnostics::default();
        data.replay = Some(ReplayState {
            log,
            name,
            at_us: start,
            playing: true,
            speed: 1.0,
            scrubbing: false,
            audible: false,
            ticked: None,
            moved: true,
        });
        data.refresh_drive();
        data
    }

    /// Moves the run on by the time since the last tick at its speed. Returns whether anything
    /// the screens show may have changed.
    pub fn replay_tick(&mut self) -> bool {
        let now = Instant::now();
        let Some(r) = self.replay.as_mut() else {
            return false;
        };
        let dt = r
            .ticked
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f64());
        let from = r.at_us;
        let playing = r.playing && !r.scrubbing;
        if playing {
            r.at_us = (from + (dt * f64::from(r.speed) * 1e6) as i64).min(r.log.end_us);
            if r.at_end() {
                r.playing = false;
            }
        }
        let moved = std::mem::take(&mut r.moved);
        let audible = playing && r.speed == 1.0 && !moved;
        let changed = moved || r.at_us != from || audible != r.audible;
        r.audible = audible;
        let (log, to) = (r.log.clone(), r.at_us);
        if to != from {
            log.advance(&mut self.dash, from, to);
        }
        self.clock = Clock::frozen(to);
        self.refresh_drive() || changed
    }

    pub fn replay_seek(&mut self, at_us: i64) {
        let Some(r) = self.replay.as_mut() else {
            return;
        };
        let at_us = at_us.clamp(r.log.start_us, r.log.end_us);
        r.at_us = at_us;
        r.moved = true;
        r.audible = false;
        self.dash = r.log.model_at(at_us);
        self.clock = Clock::frozen(at_us);
        self.refresh_drive();
    }

    pub fn replay_seek_fraction(&mut self, f: f32) {
        if let Some(r) = &self.replay {
            let at =
                r.log.start_us + (f64::from(f.clamp(0.0, 1.0)) * r.log.duration_us() as f64) as i64;
            self.replay_seek(at);
        }
    }

    pub fn replay_back(&mut self) {
        if let Some(r) = &self.replay {
            self.replay_seek(r.at_us - BACK_US);
        }
    }

    pub fn replay_toggle(&mut self) {
        let Some(r) = self.replay.as_mut() else {
            return;
        };
        let restart = !r.playing && r.at_end();
        r.playing = !r.playing;
        r.moved = true;
        if restart {
            let start = r.log.start_us;
            self.replay_seek(start);
        }
    }

    pub fn replay_speed(&mut self, speed: f32) {
        if let Some(r) = self.replay.as_mut() {
            r.speed = speed;
            r.moved = true;
        }
    }

    pub fn replay_scrub(&mut self, scrubbing: bool) {
        if let Some(r) = self.replay.as_mut() {
            r.scrubbing = scrubbing;
            r.moved = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use dash_core::chime::{Chime, Handover};
    use dash_core::dash::DriveState;
    use dash_core::wpilog::WpiLog;

    use super::*;

    fn sample() -> Option<Arc<Replay>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../.specs/pwrdrive/sample_seed1.wpilog");
        let path = std::env::var_os("PWRUP_SAMPLE_WPILOG").map_or(path, Into::into);
        let Ok(log) = WpiLog::read(&path) else {
            eprintln!("skipped: no sample log at {}", path.display());
            return None;
        };
        Some(Arc::new(Replay::from_log(&log)))
    }

    /// Plays `seconds` of wall time in 16 ms ticks.
    fn play(d: &mut MockData, seconds: f64, heard: &mut Handover, rung: &mut Vec<Chime>) {
        for _ in 0..(seconds / 0.016) as usize {
            if let Some(r) = d.replay.as_mut() {
                r.ticked = Some(Instant::now() - Duration::from_millis(16));
            }
            d.replay_tick();
            rung.extend(heard.update(crate::chime::heard(d)));
        }
    }

    #[test]
    fn time_reads_minutes_seconds_and_tenths() {
        assert_eq!(time_text(0.0), "0:00.0");
        assert_eq!(time_text(94.07), "1:34.0");
        assert_eq!(time_text(3725.95), "1:02:05.9");
        assert_eq!(speed_text(0.25), "0.25x");
        assert_eq!(speed_text(2.0), "2x");
    }

    #[test]
    fn playing_and_seeking_show_the_recorded_run() {
        let Some(log) = sample() else { return };
        let mut d = MockData::replay(log.clone(), "sample".into());
        let fsd = log
            .spans()
            .iter()
            .find(|s| s.state == DriveState::Fsd)
            .unwrap();
        d.replay_seek(fsd.from_us + 5_000_000);
        d.replay_tick();
        assert_eq!(d.drive.state, Some(DriveState::Fsd));
        assert!(d.dash.is_live() && d.drive.pose_is_live);
        assert_eq!(d.now_us(), fsd.from_us + 5_000_000);

        d.replay_seek(log.start_us + 1_000_000);
        assert_eq!(
            d.drive.state,
            Some(DriveState::Parked),
            "no state from after the seek"
        );
        assert!(d.dash.path().is_none());

        let mut heard = Handover::default();
        let mut rung = Vec::new();
        d.replay_seek(fsd.from_us - 2_000_000);
        play(&mut d, 3.0, &mut heard, &mut rung);
        assert_eq!(rung, [Chime::Engage], "FSD takes over at 1x");
        assert!((d.replay.as_ref().unwrap().at_us - (fsd.from_us + 1_000_000)).abs() < 50_000);

        d.replay_seek(fsd.from_us - 2_000_000);
        d.replay_speed(2.0);
        rung.clear();
        play(&mut d, 2.0, &mut heard, &mut rung);
        assert_eq!(rung, [], "no chime at 2x");

        d.replay_speed(1.0);
        d.replay_seek(fsd.to_us - 1_000_000);
        d.replay_scrub(true);
        rung.clear();
        for k in 0..40 {
            d.replay_seek(fsd.to_us - 1_000_000 + k * 100_000 * if k % 2 == 0 { 1 } else { -1 });
            d.replay_tick();
            rung.extend(heard.update(crate::chime::heard(&d)));
        }
        d.replay_scrub(false);
        d.replay_seek(fsd.from_us + 1_000_000);
        play(&mut d, 0.5, &mut heard, &mut rung);
        assert_eq!(
            rung,
            [],
            "scrubbing across takeovers and landing in FSD stays quiet"
        );
    }

    #[test]
    fn the_end_pauses_and_play_starts_over() {
        let Some(log) = sample() else { return };
        let mut d = MockData::replay(log.clone(), "sample".into());
        d.replay_seek(log.end_us - 100_000);
        let mut heard = Handover::default();
        play(&mut d, 0.5, &mut heard, &mut Vec::new());
        let r = d.replay.as_ref().unwrap();
        assert!(!r.playing && r.at_us == log.end_us);
        d.replay_toggle();
        let r = d.replay.as_ref().unwrap();
        assert!(r.playing && r.at_us == log.start_us);
        d.replay_back();
        assert_eq!(
            d.replay.as_ref().unwrap().at_us,
            log.start_us,
            "not before the start"
        );
        d.replay_seek_fraction(0.5);
        assert_eq!(
            d.replay.as_ref().unwrap().at_us,
            log.start_us + log.duration_us() / 2
        );
        d.replay_back();
        assert_eq!(
            d.replay.as_ref().unwrap().at_us,
            log.start_us + log.duration_us() / 2 - BACK_US
        );
    }
}
