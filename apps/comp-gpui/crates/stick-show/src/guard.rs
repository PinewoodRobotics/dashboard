//! Turns fast flashing of large areas into a steady light with a shimmer.
//!
//! The limits are those of the web accessibility guideline: at most three flashes in any second, a flash being two
//! opposing changes of at least a tenth of full brightness, the darker one under 80 percent, and the same for
//! saturated red. It looks at the unguarded picture around a time and remembers nothing, so any time can be drawn on
//! its own.

use alloc::collections::VecDeque;

use crate::color::{luminance, mix_rgb};
use crate::layout::LedPart;
use crate::math::{floor, fract};
use crate::place::{is_left, part};
use crate::player::{Frame, Stage, StickFrame};

/// Seconds between samples.
const STEP: f64 = 0.02;
const GOLDEN: f64 = 0.618_033_988_749_895;
/// Samples in one second.
const SECOND: i64 = 50;
/// The guard starts and ends its work this many samples early and late.
const EASE: i64 = 12;
const SWING: f32 = 0.1;
const DARK_ENOUGH: f32 = 0.8;
const MOST_FLASHES: usize = 3;
const AREAS: usize = 5;
const SIGNALS: usize = AREAS * 2 * 2;

struct Sample {
    index: i64,
    /// Mean light, then mean saturated red, of the areas of each stick.
    signals: [f32; SIGNALS],
}

#[derive(Default)]
pub struct FlashGuard {
    /// Neighbours on a fixed raster.
    samples: VecDeque<Sample>,
    /// For the average, which has to be evenly spaced to be steady. Only filled where the guard works.
    pictures: VecDeque<(i64, Frame)>,
    /// How much of the movement may stay, by raster index.
    raw: VecDeque<(i64, f32)>,
}

fn areas(stick: &StickFrame, out: &mut [f32]) {
    let mut count = [0.0; AREAS];
    for (led, rgb) in stick.iter().enumerate() {
        let sum = rgb[0] + rgb[1] + rgb[2];
        let red = if sum > 0.0 && rgb[0] / sum >= 0.8 { rgb[0] } else { 0.0 };
        let left = is_left(led);
        let grip = part(led) == LedPart::Grip;
        for (area, inside) in [true, left, !left, grip, !grip].into_iter().enumerate() {
            if inside {
                count[area] += 1.0;
                out[area] += luminance(*rgb);
                out[AREAS + area] += red;
            }
        }
    }
    for area in 0..AREAS {
        out[area] /= count[area];
        out[AREAS + area] /= count[area];
    }
}

impl FlashGuard {
    pub fn clear(&mut self) {
        self.samples.clear();
        self.pictures.clear();
        self.raw.clear();
    }

    /// Makes the raster from `first` to `last` available.
    fn fetch(&mut self, stage: &Stage, first: i64, last: i64) {
        let known = |s: &VecDeque<Sample>| s.front().zip(s.back()).map(|(a, b)| (a.index, b.index));
        if known(&self.samples).is_none_or(|(from, to)| last < from - 1 || first > to + 1) {
            self.samples.clear();
        }
        let make = |index: i64| {
            // Not evenly spaced, or a light that flashes in step with the samples would look steady.
            let picture = stage.frame((index as f64 + fract(index as f64 * GOLDEN)) * STEP);
            let mut signals = [0.0; SIGNALS];
            areas(&picture.left, &mut signals[..AREAS * 2]);
            areas(&picture.right, &mut signals[AREAS * 2..]);
            Sample { index, signals }
        };
        let (mut from, mut to) = known(&self.samples).unwrap_or((first, first - 1));
        while from > first {
            from -= 1;
            self.samples.push_front(make(from));
        }
        while to < last {
            to += 1;
            self.samples.push_back(make(to));
        }
        const KEEP: usize = 8 * SECOND as usize;
        while self.samples.len() > KEEP && self.samples.front().is_some_and(|s| s.index < first) {
            self.samples.pop_front();
        }
        while self.samples.len() > KEEP && self.samples.back().is_some_and(|s| s.index > last) {
            self.samples.pop_back();
        }
    }

    fn sample(&self, index: i64) -> Option<&Sample> {
        self.samples.get((index - self.samples.front()?.index) as usize)
    }

    /// The largest share of the movement around one sample that is not flashing.
    fn raw_at(&mut self, stage: &Stage, index: i64) -> f32 {
        if let Some((_, share)) = self.raw.iter().rev().find(|(known, _)| *known == index) {
            return *share;
        }
        self.fetch(stage, index - SECOND, index + SECOND);
        let mut share: f32 = 1.0;
        for signal in 0..SIGNALS {
            let series = (index - SECOND..=index + SECOND).filter_map(|i| Some(self.sample(i)?.signals[signal]));
            share = share.min(allowed(series));
        }
        if self.raw.len() >= 4 * EASE as usize + 8 {
            self.raw.pop_front();
        }
        self.raw.push_back((index, share));
        share
    }

    fn eased_at(&mut self, stage: &Stage, index: i64) -> f32 {
        // The smallest share nearby, then a triangle over it, never lets a flash through on the way in or out.
        let raw: [f32; 4 * EASE as usize + 1] =
            core::array::from_fn(|i| self.raw_at(stage, index - 2 * EASE + i as i64));
        if raw.iter().all(|share| *share == 1.0) {
            return 1.0;
        }
        let wide = 2 * EASE as usize + 1;
        let (mut sum, mut weights) = (0.0, 0.0);
        for (i, window) in raw.windows(wide).enumerate() {
            let weight = (EASE + 1 - (i as i64 - EASE).abs()) as f32;
            sum += weight * window.iter().copied().fold(1.0, f32::min);
            weights += weight;
        }
        sum / weights
    }

    /// 1: the picture stays as it is.
    pub fn strength(&mut self, stage: &Stage, seconds: f64) -> f32 {
        let index = floor(seconds / STEP);
        let t = (seconds / STEP - index) as f32;
        let from = self.eased_at(stage, index as i64);
        let to = self.eased_at(stage, index as i64 + 1);
        from + (to - from) * t
    }

    /// The mean picture of the second around a raster index.
    fn average(&mut self, stage: &Stage, index: i64) -> Frame {
        let (from, to) = (index - SECOND / 2, index + SECOND / 2);
        // A frame needs two neighbouring averages, so the one before stays.
        while self.pictures.front().is_some_and(|(i, _)| *i < from - 1) {
            self.pictures.pop_front();
        }
        if self.pictures.front().is_some_and(|(i, _)| *i > from) {
            self.pictures.clear();
        }
        let next = self.pictures.back().map_or(from, |(i, _)| i + 1);
        self.pictures.extend((next..=to).map(|i| (i, stage.frame(i as f64 * STEP))));
        let wanted = self.pictures.iter().filter(|(i, _)| (from..=to).contains(i));
        let sum = wanted
            .fold(Frame::BLACK, |sum, (_, picture)| sum.zip(picture, |a, b| core::array::from_fn(|c| a[c] + b[c])));
        sum.zip(&sum, |a, _| a.map(|v| v / (SECOND + 1) as f32))
    }

    pub fn frame(&mut self, stage: &Stage, seconds: f64) -> Frame {
        let picture = stage.frame(seconds);
        if !(0.0..stage.length).contains(&seconds) {
            return picture;
        }
        let strength = self.strength(stage, seconds);
        if strength >= 1.0 {
            return picture;
        }
        let index = floor(seconds / STEP);
        let t = (seconds / STEP - index) as f32;
        let from = self.average(stage, index as i64);
        let to = self.average(stage, index as i64 + 1);
        let average = from.zip(&to, |a, b| mix_rgb(a, b, t));
        average.zip(&picture, |a, b| mix_rgb(a, b, strength))
    }
}

/// Walks the turning points of two seconds of one signal. More than three flashes in any one second that holds the
/// middle limit its swings to a tenth.
fn allowed(series: impl Iterator<Item = f32>) -> f32 {
    let mut changes = [0i64; 2 * SECOND as usize + 2];
    let mut count = 0;
    let mut largest: f32 = 0.0;
    let mut rising: Option<bool> = None;
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for (at, value) in series.enumerate() {
        low = low.min(value);
        high = high.max(value);
        let falls = rising != Some(false) && high - value >= SWING && value < DARK_ENOUGH;
        let rises = rising != Some(true) && value - low >= SWING && low < DARK_ENOUGH;
        if !falls && !rises {
            continue;
        }
        if rising.is_some() {
            largest = largest.max(high - low);
        }
        // The turning point behind this change stays as one end, the other end follows the signal from here.
        if falls {
            low = value
        } else {
            high = value
        }
        rising = Some(rises);
        changes[count] = at as i64;
        count += 1;
    }
    largest = largest.max(high - low);
    let changes = &changes[..count];
    let flashing = changes.iter().enumerate().any(|(i, first)| {
        let inside = changes[i..].iter().take_while(|at| **at < first + SECOND).count();
        *first <= SECOND && first + SECOND > SECOND && inside / 2 > MOST_FLASHES
    });
    if flashing { (SWING * 0.75 / largest).min(1.0) } else { 1.0 }
}
