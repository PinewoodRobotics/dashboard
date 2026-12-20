//! The chime when an AI takes the robot and the one when a driver takes it back: when they sound,
//! and the sound itself, made here so that there are no audio files to keep.

use std::f64::consts::PI;

use crate::drive_state::DriveState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    /// Two notes up.
    Engage,
    /// The same two down.
    Disengage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    Nobody,
    Human,
    Ai,
}

/// Watches who drives and says when a chime is due. The first state it learns, and the first after
/// it was told `None`, only sets where it starts: that covers the launch, a reconnect and a switch
/// between the demo and a robot.
#[derive(Clone, Debug, Default)]
pub struct Handover {
    driver: Option<Driver>,
}

impl Handover {
    /// `state` is `None` while who drives is not known, as when the link is down.
    pub fn update(&mut self, state: Option<DriveState>) -> Option<Chime> {
        let Some(state) = state else {
            self.driver = None;
            return None;
        };
        let before = self.driver;
        let driver = match state {
            DriveState::Human => Driver::Human,
            DriveState::Auto | DriveState::Fsd => Driver::Ai,
            // A pause, as between autonomous and teleop: whoever drove before it drives after.
            DriveState::Hold | DriveState::Fault => before.unwrap_or(Driver::Nobody),
            DriveState::Parked | DriveState::Test | DriveState::Estop => Driver::Nobody,
        };
        self.driver = Some(driver);
        match (before?, driver) {
            (Driver::Nobody | Driver::Human, Driver::Ai) => Some(Chime::Engage),
            (Driver::Ai, Driver::Human) => Some(Chime::Disengage),
            _ => None,
        }
    }
}

pub const SAMPLE_RATE: u32 = 48_000;
pub const LENGTH_S: f64 = 0.7;
/// About -9 dBFS: clear over a laptop speaker without being loud.
pub const PEAK: f64 = 0.35;
/// A5 and E6, a fifth apart.
pub const NOTES_HZ: [f64; 2] = [880.0, 1318.51];
pub const SECOND_NOTE_S: f64 = 0.12;
const NOTE_GAINS: [f64; 2] = [0.85, 1.0];
const ATTACK_S: f64 = 0.006;
const FADE_OUT_S: f64 = 0.1;
/// Ratio to the note, level and decay time. The faint 2.76 and 5.4, a glockenspiel bar's
/// overtones, are what make it ring like a bell rather than beep.
const PARTIALS: [(f64, f64, f64); 4] = [
    (1.0, 1.0, 0.22),
    (2.0, 0.2, 0.11),
    (2.76, 0.07, 0.05),
    (5.4, 0.025, 0.025),
];

/// Mono, at [`SAMPLE_RATE`], peaking at [`PEAK`].
pub fn samples(chime: Chime) -> Vec<f64> {
    let notes = match chime {
        Chime::Engage => NOTES_HZ,
        Chime::Disengage => [NOTES_HZ[1], NOTES_HZ[0]],
    };
    let len = (LENGTH_S * f64::from(SAMPLE_RATE)).round() as usize;
    let mut out: Vec<f64> = (0..len)
        .map(|i| {
            let t = i as f64 / f64::from(SAMPLE_RATE);
            let mut sum = 0.0;
            for (n, (&hz, gain)) in notes.iter().zip(NOTE_GAINS).enumerate() {
                let t = t - n as f64 * SECOND_NOTE_S;
                if t >= 0.0 {
                    sum += gain * note(hz, t);
                }
            }
            sum * raised_cosine(((LENGTH_S - t) / FADE_OUT_S).min(1.0))
        })
        .collect();
    let peak = out.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
    for s in &mut out {
        *s *= PEAK / peak;
    }
    out
}

fn note(hz: f64, t: f64) -> f64 {
    let attack = raised_cosine((t / ATTACK_S).min(1.0));
    let ring: f64 = PARTIALS
        .iter()
        .map(|&(ratio, level, decay_s)| {
            level * (-t / decay_s).exp() * (2.0 * PI * hz * ratio * t).sin()
        })
        .sum();
    attack * ring
}

/// 0 at 0, 1 at 1, with no corner at either end, so neither makes a click.
fn raised_cosine(x: f64) -> f64 {
    0.5 - 0.5 * (PI * x.clamp(0.0, 1.0)).cos()
}

/// A 16-bit PCM WAV file, which both NSSound and Windows' PlaySound take from memory.
pub fn wav(chime: Chime) -> Vec<u8> {
    let pcm: Vec<i16> = samples(chime)
        .iter()
        .map(|s| (s * f64::from(i16::MAX)).round() as i16)
        .collect();
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use DriveState::*;

    fn chimes(states: &[Option<DriveState>]) -> Vec<Option<Chime>> {
        let mut handover = Handover::default();
        states.iter().map(|&s| handover.update(s)).collect()
    }

    const E: Option<Chime> = Some(Chime::Engage);
    const D: Option<Chime> = Some(Chime::Disengage);

    #[test]
    fn a_match_rings_as_autonomous_starts_and_as_the_driver_takes_over() {
        let states = [Parked, Auto, Auto, Hold, Hold, Human, Human, Parked].map(Some);
        assert_eq!(chimes(&states), [None, E, None, None, None, D, None, None]);
    }

    #[test]
    fn self_driving_in_teleop_rings_both_ways() {
        let states = [Human, Fsd, Fsd, Human, Fsd, Human].map(Some);
        assert_eq!(chimes(&states), [None, E, None, D, E, D]);
        assert_eq!(chimes(&[Parked, Fsd].map(Some)), [None, E]);
    }

    #[test]
    fn the_first_state_known_never_rings() {
        for first in [Auto, Fsd, Human, Hold, Fault, Parked] {
            assert_eq!(chimes(&[Some(first)]), [None], "{first:?}");
        }
        assert_eq!(chimes(&[None, Some(Auto), Some(Auto)]), [None, None, None]);
        assert_eq!(chimes(&[Some(Hold), Some(Human)]), [None, None]);
    }

    #[test]
    fn a_lost_link_starts_over_and_rings_nothing_when_it_returns() {
        let states = [Some(Auto), None, Some(Human), Some(Human), None, Some(Fsd)];
        assert_eq!(chimes(&states), [None; 6]);
    }

    #[test]
    fn stopping_and_parking_ring_nothing() {
        let states = [Parked, Human, Parked, Test, Parked, Human, Estop, Parked].map(Some);
        assert_eq!(chimes(&states), [None; 8]);
        assert_eq!(
            chimes(&[Parked, Auto, Parked, Parked].map(Some)),
            [None, E, None, None]
        );
        assert_eq!(
            chimes(&[Parked, Auto, Estop, Human].map(Some)),
            [None, E, None, None]
        );
    }

    #[test]
    fn a_disable_keeps_who_drove() {
        assert_eq!(
            chimes(&[Human, Fsd, Fault, Human].map(Some)),
            [None, E, None, D]
        );
        assert_eq!(chimes(&[Human, Fault, Human].map(Some)), [None, None, None]);
        assert_eq!(
            chimes(&[Parked, Auto, Hold, Parked, Human].map(Some)),
            [None, E, None, None, None]
        );
    }

    fn level(samples: &[f64], hz: f64, from_s: f64, to_s: f64) -> f64 {
        let rate = f64::from(SAMPLE_RATE);
        let window = &samples[(from_s * rate) as usize..(to_s * rate) as usize];
        let (re, im) = window
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(re, im), (i, s)| {
                let phase = 2.0 * PI * hz * i as f64 / rate;
                (re + s * phase.cos(), im + s * phase.sin())
            });
        re.hypot(im) / window.len() as f64
    }

    #[test]
    fn engage_goes_up_and_disengage_comes_down() {
        let [low, high] = NOTES_HZ;
        let early = (0.01, 0.11);
        let late = (SECOND_NOTE_S + 0.01, SECOND_NOTE_S + 0.11);
        let up = samples(Chime::Engage);
        assert!(level(&up, low, early.0, early.1) > 10.0 * level(&up, high, early.0, early.1));
        assert!(level(&up, high, late.0, late.1) > level(&up, low, late.0, late.1));
        let down = samples(Chime::Disengage);
        assert!(level(&down, high, early.0, early.1) > 10.0 * level(&down, low, early.0, early.1));
        assert!(level(&down, low, late.0, late.1) > level(&down, high, late.0, late.1));
    }

    #[test]
    fn the_chimes_are_short_soft_and_click_free() {
        for chime in [Chime::Engage, Chime::Disengage] {
            let s = samples(chime);
            assert_eq!(s.len(), (LENGTH_S * f64::from(SAMPLE_RATE)) as usize);
            let peak = s.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            assert!((peak - PEAK).abs() < 1e-9, "{chime:?} peaks at {peak}");
            assert_eq!(s[0], 0.0);
            assert!(s.last().unwrap().abs() < 1e-6);
            let steepest = s
                .windows(2)
                .fold(0.0_f64, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(steepest < 0.15, "{chime:?} jumps by {steepest}");
            let mean = s.iter().sum::<f64>() / s.len() as f64;
            assert!(mean.abs() < 1e-3, "{chime:?} has a DC offset of {mean}");
            let tail = &s[s.len() - (0.05 * f64::from(SAMPLE_RATE)) as usize..];
            assert!(
                tail.iter().all(|x| x.abs() < 0.02),
                "{chime:?} rings to the end"
            );
        }
    }

    #[test]
    fn the_wav_header_says_what_follows() {
        let wav = wav(Chime::Engage);
        let u32_at = |i: usize| u32::from_le_bytes(wav[i..i + 4].try_into().unwrap());
        let u16_at = |i: usize| u16::from_le_bytes(wav[i..i + 2].try_into().unwrap());
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32_at(4) as usize, wav.len() - 8);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(
            (u16_at(20), u16_at(22), u32_at(24), u16_at(34)),
            (1, 1, SAMPLE_RATE, 16)
        );
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32_at(40) as usize, samples(Chime::Engage).len() * 2);
        let loudest = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b).unsigned_abs())
            .max()
            .unwrap();
        assert_eq!(loudest, (PEAK * f64::from(i16::MAX)).round() as u16);
    }
}
