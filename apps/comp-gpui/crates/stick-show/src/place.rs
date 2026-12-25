//! Where each light sits on the path of a pattern.
//!
//! Patterns do not move in millimetres: 69 percent of the height of a stick has no lights, and a sweep would be dark
//! for most of its time. They move along paths on which every gap above `GAP` is shortened to it.

use alloc::vec::Vec;

use crate::layout::{LEDS, LedPart, layout};
use crate::math::wrap;
use crate::model::{Part, Target};

const GAP: f32 = 24.0;
const GAP_DEGREES: f32 = 45.0;
/// A path shorter than this has no direction of its own.
const FLAT: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    Around,
    Across,
    Away,
    Up,
    Out(Origin),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Ring,
    Grip,
    LeftKeys,
    RightKeys,
}

impl Origin {
    fn mm(self) -> [f32; 3] {
        match self {
            Origin::Ring => [0.0, 0.0, 0.0],
            Origin::Grip => {
                // The top of the head, so that a circle runs down the strip.
                let [_, middle, _] = centre(|led| part(led) == LedPart::Grip);
                centre(|led| part(led) == LedPart::Grip && mm(led)[1] > middle)
            }
            Origin::LeftKeys => centre(|led| part(led) == LedPart::LeftKeys),
            Origin::RightKeys => centre(|led| part(led) == LedPart::RightKeys),
        }
    }
}

fn centre(wanted: impl Fn(usize) -> bool) -> [f32; 3] {
    let places: Vec<[f32; 3]> = (0..LEDS).filter(|led| wanted(*led)).map(mm).collect();
    core::array::from_fn(|axis| places.iter().map(|at| at[axis]).sum::<f32>() / places.len() as f32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symmetry {
    Off,
    Mirror,
    Opposite,
}

/// One light as a pattern sees it.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub on: bool,
    /// 0 to `span`.
    pub x: f32,
    /// 1, or about 2 when the pattern travels over both sticks.
    pub span: f32,
    /// How far apart the lights are, in units of x. Narrower shapes would flicker on their way.
    pub spacing: f32,
    /// x = span is next to x = 0.
    pub looped: bool,
    /// The light whose picture this one shows.
    pub led: u8,
    /// Cycles this light runs ahead of the block.
    pub shift: f32,
    pub right_stick: bool,
}

impl Place {
    const OFF: Place =
        Place { on: false, x: 0.0, span: 1.0, spacing: 0.125, looped: false, led: 0, shift: 0.0, right_stick: false };

    pub fn part(&self) -> LedPart {
        part(self.led as usize)
    }

    pub fn mm(&self) -> [f32; 3] {
        mm(self.led as usize)
    }
}

pub type Places = [Place; LEDS];

pub fn part(led: usize) -> LedPart {
    layout().leds[led].part
}

pub fn mm(led: usize) -> [f32; 3] {
    layout().leds[led].mm.map(|v| v as f32)
}

pub fn mirror(led: usize) -> usize {
    layout().mirror[led] as usize
}

pub fn is_left(led: usize) -> bool {
    mm(led)[0] < 0.0
}

pub type Set = [bool; LEDS];

fn in_part(led: usize, wanted: Part) -> bool {
    match wanted {
        Part::Grip => part(led) == LedPart::Grip,
        Part::Ring => part(led) == LedPart::Ring,
        Part::LeftKeys => part(led) == LedPart::LeftKeys,
        Part::RightKeys => part(led) == LedPart::RightKeys,
        Part::LeftHalf => is_left(led),
        Part::RightHalf => !is_left(led),
    }
}

/// The groups of lights that each run their own copy: one, or one for each part.
fn groups(target: &Target, split: bool) -> Vec<Set> {
    let set = |test: &dyn Fn(usize) -> bool| core::array::from_fn::<bool, LEDS, _>(test);
    let covered = covered(target);
    if let Target::Parts { parts, each: true } = target {
        return parts.iter().map(|p| set(&|led| in_part(led, *p))).collect();
    }
    if split {
        return [Part::LeftKeys, Part::Ring, Part::Grip, Part::RightKeys]
            .iter()
            .map(|p| set(&|led| covered[led] && in_part(led, *p)))
            .collect();
    }
    alloc::vec![covered]
}

pub fn covered(target: &Target) -> Set {
    core::array::from_fn(|led| match target {
        Target::All => true,
        Target::Parts { parts, .. } => parts.iter().any(|p| in_part(led, *p)),
        Target::Leds { leds } => leds.contains(&(led as u8)),
    })
}

/// The path over one stick.
/// `split`: each part of the stick gets the whole path.
pub fn places(target: &Target, path: Path, symmetry: Symmetry, split: bool) -> Places {
    let mut all = [Place::OFF; LEDS];
    for group in groups(target, split) {
        let fitted = match symmetry {
            Symmetry::Off => fit(&group, path),
            _ => {
                let half: Set = core::array::from_fn(|led| is_left(led) && (group[led] || group[mirror(led)]));
                let left = fit(&half, path);
                core::array::from_fn(|led| {
                    let source = if is_left(led) { led } else { mirror(led) };
                    let later = symmetry == Symmetry::Opposite && !is_left(led);
                    Place { on: group[led], shift: if later { -0.5 } else { 0.0 }, ..left[source] }
                })
            }
        };
        for led in 0..LEDS {
            if fitted[led].on && !all[led].on {
                all[led] = fitted[led];
            }
        }
    }
    all
}

fn fit(set: &Set, path: Path) -> Places {
    let mut places: Places = core::array::from_fn(|led| Place { led: led as u8, ..Place::OFF });
    let count = set.iter().filter(|on| **on).count();
    if count == 0 {
        return places;
    }
    let looped = path == Path::Around && fills_loop(set);
    let xs = if looped { turn(set) } else { line(set, path) };
    let spacing = if looped { 0.125 } else { spacing(set, &xs) };
    for led in 0..LEDS {
        places[led] = Place { on: set[led], x: xs[led], spacing, looped, ..places[led] };
    }
    places
}

fn whole(set: &Set, wanted: LedPart) -> bool {
    (0..LEDS).all(|led| part(led) != wanted || set[led])
}

fn fills_loop(set: &Set) -> bool {
    whole(set, LedPart::Ring)
        || whole(set, LedPart::Grip)
        || whole(set, LedPart::LeftKeys) && whole(set, LedPart::RightKeys)
}

/// Degrees clockwise from above, 0 = away from the driver.
fn bearing(led: usize) -> f32 {
    let [x, y, _] = mm(led);
    let degrees = layout().leds[led].bearing.map(|b| b as f32);
    wrap(degrees.unwrap_or_else(|| libm::atan2f(x, y).to_degrees()), 360.0)
}

fn turn(set: &Set) -> [f32; LEDS] {
    let only_keys = (0..LEDS).all(|led| !set[led] || matches!(part(led), LedPart::LeftKeys | LedPart::RightKeys));
    if !only_keys {
        return core::array::from_fn(|led| bearing(led) / 360.0);
    }
    core::array::from_fn(|led| {
        let before = (0..LEDS).filter(|other| set[*other] && bearing(*other) < bearing(led)).count();
        let count = set.iter().filter(|on| **on).count();
        (before as f32 + 0.5) / count as f32
    })
}

/// Sorts by the raw coordinate, shortens the gaps and scales to 0..1.
fn squeeze(set: &Set, raw: impl Fn(usize) -> f32, gap: f32) -> [f32; LEDS] {
    let mut order: Vec<usize> = (0..LEDS).filter(|led| set[*led]).collect();
    order.sort_by(|a, b| raw(*a).total_cmp(&raw(*b)));
    let mut xs = [0.0; LEDS];
    let mut at = 0.0;
    for pair in order.windows(2) {
        at += (raw(pair[1]) - raw(pair[0])).min(gap);
        xs[pair[1]] = at;
    }
    if at > 0.0 {
        xs.iter_mut().for_each(|x| *x /= at);
    } else {
        order.iter().for_each(|led| xs[*led] = 0.5);
    }
    xs
}

fn extent(set: &Set, axis: usize) -> f32 {
    let values = (0..LEDS).filter(|led| set[*led]).map(|led| mm(led)[axis]);
    let (low, high) = values.fold((f32::MAX, f32::MIN), |(low, high), v| (low.min(v), high.max(v)));
    high - low
}

fn line(set: &Set, path: Path) -> [f32; LEDS] {
    let along = |axis: usize| {
        let longest =
            (0..3).fold(axis, |best, other| if extent(set, other) > extent(set, best) { other } else { best });
        let axis = if extent(set, axis) < FLAT { longest } else { axis };
        squeeze(set, |led| mm(led)[axis], GAP)
    };
    match path {
        Path::Across => along(0),
        Path::Away => along(1),
        Path::Up => up(set),
        Path::Out(origin) => {
            let from = origin.mm();
            let distance = |led: usize| {
                let at = mm(led);
                let d = [at[0] - from[0], at[1] - from[1], at[2] - from[2]];
                libm::sqrtf(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            };
            squeeze(set, distance, GAP)
        }
        Path::Around => {
            let mut bearings: Vec<f32> = (0..LEDS).filter(|led| set[*led]).map(bearing).collect();
            bearings.sort_by(f32::total_cmp);
            let n = bearings.len();
            let gap_after = |i: usize| wrap(bearings[(i + 1) % n] - bearings[i], 360.0);
            let widest = (0..n).fold(n - 1, |best, i| if gap_after(i) > gap_after(best) + 0.01 { i } else { best });
            let first = bearings[(widest + 1) % n];
            squeeze(set, |led| wrap(bearing(led) - first, 360.0), GAP_DEGREES)
        }
    }
}

/// Keys and ring from near to far, then up the grip and over its top.
fn up(set: &Set) -> [f32; LEDS] {
    let base: Set = core::array::from_fn(|led| set[led] && part(led) != LedPart::Grip);
    let grip: Set = core::array::from_fn(|led| set[led] && part(led) == LedPart::Grip);
    let both = base.contains(&true) && grip.contains(&true);
    let low = squeeze(&base, |led| mm(led)[1], GAP);
    let high = squeeze(&grip, |led| mm(led)[1] + mm(led)[2], GAP);
    core::array::from_fn(|led| match (both, grip[led]) {
        (false, false) => low[led],
        (false, true) => high[led],
        (true, false) => low[led] * 0.4,
        (true, true) => 0.5 + high[led] * 0.5,
    })
}

fn spacing(set: &Set, xs: &[f32; LEDS]) -> f32 {
    let mut sorted: Vec<f32> = (0..LEDS).filter(|led| set[*led]).map(|led| xs[led]).collect();
    sorted.sort_by(f32::total_cmp);
    let mut gaps: Vec<f32> = sorted.windows(2).map(|pair| pair[1] - pair[0]).filter(|gap| *gap > 0.01).collect();
    if gaps.is_empty() {
        return 1.0;
    }
    gaps.sort_by(f32::total_cmp);
    gaps[gaps.len() / 2].max(gaps[gaps.len() - 1] * 0.7)
}

/// One path over both sticks. On a loop it is a figure of eight: clockwise round the left stick from its right side,
/// then anticlockwise round the right stick from its left side.
pub fn travel(one: &Places, right_stick: bool) -> Places {
    core::array::from_fn(|led| {
        let place = one[led];
        let gap = if place.looped { 0.0 } else { place.spacing.min(0.3) };
        let x = match (place.looped, right_stick) {
            (true, false) => (place.x + 0.75) % 1.0,
            (true, true) => 1.0 + (1.75 - place.x) % 1.0,
            (false, false) => place.x,
            (false, true) => 1.0 + gap + place.x,
        };
        Place { x, span: 2.0 + gap, ..place }
    })
}
