//! What patterns hear: the stored analysis, or a stand-in made from the beat.

use alloc::vec::Vec;

use crate::math::{floor, fract, mix};
use crate::model::{Band, Grid, Music};

const RATE: f64 = 50.0;

pub struct Sound {
    offset: f64,
    /// Bass, mid, treble, level. Empty without music.
    envelopes: Option<[Vec<u8>; 4]>,
    hits: [Vec<Hit>; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Show time.
    pub at: f64,
    pub strength: f32,
    pub index: i64,
}

fn slot(band: Band) -> usize {
    match band {
        Band::Bass => 0,
        Band::Mid => 1,
        Band::Treble => 2,
        Band::Level => 3,
    }
}

impl Sound {
    pub fn new(music: Option<&Music>) -> Sound {
        let Some(music) = music else {
            return Sound { offset: 0.0, envelopes: None, hits: Default::default() };
        };
        let offset = music.offset_ms / 1000.0;
        let hits = |list: &[f64]| {
            list.as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .map(|(index, pair)| Hit {
                    at: pair[0] / 1000.0 - offset,
                    strength: (pair[1] / 100.0) as f32,
                    index: index as i64,
                })
                .collect::<Vec<_>>()
        };
        let stored = &music.envelopes;
        let envelopes = [&stored.bass, &stored.mid, &stored.treble, &stored.level]
            .map(|text| decode_base64(text).unwrap_or_default());
        Sound {
            offset,
            envelopes: Some(envelopes),
            hits: [hits(&music.hits.bass), hits(&music.hits.mid), hits(&music.hits.treble)],
        }
    }

    /// 0..1 at a show time.
    pub fn envelope(&self, band: Band, seconds: f64, grid: &Grid) -> f32 {
        let Some(envelopes) = &self.envelopes else { return beat_envelope(band, seconds, grid) };
        let place = (seconds + self.offset) * RATE;
        let index = floor(place);
        let sample = |at: f64| {
            let byte = if at < 0.0 { None } else { envelopes[slot(band)].get(at as usize) };
            byte.copied().unwrap_or(0) as f32 / 255.0
        };
        mix(sample(index), sample(index + 1.0), (place - index) as f32)
    }

    /// The mean over the `smooth` seconds before.
    pub fn smoothed(&self, band: Band, seconds: f64, smooth: f64, grid: &Grid) -> f32 {
        let steps = libm::ceil(smooth * RATE).clamp(0.0, 25.0) as u32;
        let sum: f32 =
            (0..=steps).map(|i| self.envelope(band, seconds - smooth * i as f64 / steps.max(1) as f64, grid)).sum();
        sum / (steps + 1) as f32
    }

    /// The envelope with a slow fall: the largest over the last 1.5 s of the envelope less `fall` a second.
    pub fn falling(&self, band: Band, seconds: f64, fall: f32, grid: &Grid) -> f32 {
        let mut top = self.envelope(band, seconds, grid);
        let last = floor(seconds * RATE);
        for i in 0..(1.5 * RATE) as i64 {
            let at = (last - i as f64) / RATE;
            top = top.max(self.envelope(band, at, grid) - fall * (seconds - at) as f32);
        }
        top.max(0.0)
    }

    /// Calls `each` for the hits from `from` to `to`, latest first.
    pub fn hits(&self, band: Band, from: f64, to: f64, grid: &Grid, mut each: impl FnMut(Hit)) {
        if self.envelopes.is_some() {
            // Loudness has no hits of its own. The bass is the closest thing to a beat.
            let list = &self.hits[slot(band) % 3];
            let end = list.partition_point(|hit| hit.at <= to);
            list[..end].iter().rev().take_while(|hit| hit.at >= from).for_each(|hit| each(*hit));
            return;
        }
        let per_beat = if band == Band::Treble { 2.0 } else { 1.0 };
        let first = libm::ceil(grid.beat_at(from) * per_beat - 1e-6) as i64;
        let last = floor(grid.beat_at(to) * per_beat + 1e-6) as i64;
        for index in (first..=last).rev() {
            let beat = index as f64 / per_beat;
            if band == Band::Mid && grid.beat_in_bar(beat).is_multiple_of(2) {
                continue;
            }
            each(Hit { at: grid.time_of_beat(beat), strength: 1.0, index });
        }
    }
}

fn beat_envelope(band: Band, seconds: f64, grid: &Grid) -> f32 {
    let beat = grid.beat_at(seconds);
    let falling = |share: f64| (1.0 - share as f32).max(0.0);
    let bass = falling(fract(beat) * 2.0);
    let treble = 0.6 * falling(fract(beat * 2.0) * 2.0);
    let mid = 0.4;
    match band {
        Band::Bass => bass,
        Band::Mid => mid,
        Band::Treble => treble,
        Band::Level => (bass + mid + treble) / 3.0,
    }
}

pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim_end_matches('=').as_bytes();
    if !text.len().is_multiple_of(4) || digits.len() % 4 == 1 || text.len() - digits.len() > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    for chunk in digits.chunks(4) {
        let mut word = 0u32;
        for byte in chunk {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            word = word << 6 | value as u32;
        }
        word <<= 6 * (4 - chunk.len());
        out.extend_from_slice(&word.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

#[cfg(feature = "next-f2")]
pub fn encode_base64(bytes: &[u8]) -> alloc::string::String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = alloc::string::String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().fold(0u32, |word, b| word << 8 | *b as u32) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            let digit = DIGITS[(word >> (18 - 6 * i) & 63) as usize] as char;
            out.push(if i <= chunk.len() { digit } else { '=' });
        }
    }
    out
}
