//! The eleven ways a light can behave. Each is a function of place and time only.
//!
//! Edges in space are drawn in linear light, so that a shape moving between two lights keeps its total brightness.
//! Fades in time and trails are squared, which the eye sees as even.

use crate::color::{Rgb, mix_rgb};
use crate::layout::LedPart;
use crate::look::{CompiledLook, Direction, Kind, N, Numbers, Sample};
use crate::math::{floor, fract, hash, mix, noise, random, smooth, sq, swell, wrap};
use crate::model::{Band, Grid};
use crate::place::{Path, Place, is_left};
use crate::sound::Sound;

/// One look at one moment.
pub struct Scene<'a> {
    pub look: &'a CompiledLook,
    pub numbers: Numbers,
    /// Cycles since the start of the block.
    pub cycle: f64,
    pub start: f64,
    pub t: f64,
    pub sound: &'a Sound,
    pub grid: &'a Grid,
    levels: [Meter; 4],
}

#[derive(Clone, Copy, Default)]
struct Meter {
    now: f32,
    peak: f32,
}

const BANDS: [Band; 4] = [Band::Bass, Band::Mid, Band::Treble, Band::Level];

impl<'a> Scene<'a> {
    pub fn new(
        look: &'a CompiledLook,
        numbers: Numbers,
        cycle: f64,
        start: f64,
        t: f64,
        sound: &'a Sound,
        grid: &'a Grid,
    ) -> Scene<'a> {
        let mut scene = Scene { look, numbers, cycle, start, t, sound, grid, levels: Default::default() };
        if look.kind == Kind::Meter {
            let (fall, gain) = (scene.n(N::Fall), scene.n(N::Sensitivity));
            scene.levels = BANDS.map(|band| Meter {
                now: (sound.falling(band, t, fall, grid) * gain).min(1.0),
                peak: (sound.falling(band, t, fall * 0.35, grid) * gain).min(1.0),
            });
        }
        scene
    }

    fn n(&self, name: N) -> f32 {
        self.numbers[name as usize]
    }

    pub fn sample(&self, place: &Place) -> Sample {
        let cycle = self.cycle + place.shift as f64;
        let mut sample = match self.look.kind {
            Kind::Glow => self.glow(place, cycle),
            Kind::Sweep => self.sweep(place, cycle),
            Kind::Ripple => self.ripple(place, cycle),
            Kind::Wave => self.wave(place, cycle),
            Kind::Fill => self.fill(place, cycle),
            Kind::Pulse => self.pulse(place, cycle),
            Kind::Sparkle => self.sparkle(place, cycle, self.n(N::Density)),
            Kind::Flow => self.flow(place, cycle),
            Kind::Turns => self.turns(place, cycle),
            Kind::Meter => self.meter(place, cycle),
            Kind::Paint => self.paint(place, cycle),
            Kind::Unknown => Sample::default(),
        };
        let smallest = self.n(N::Smallest);
        sample.light = smallest + (1.0 - smallest) * sample.light.clamp(0.0, 1.0);
        sample
    }

    fn glow(&self, place: &Place, cycle: f64) -> Sample {
        let depth = self.n(N::Depth);
        let at = cycle - (self.n(N::Spread) * place.x) as f64;
        let phase = fract(at) as f32;
        let bump = |start: f32, length: f32| {
            let age = phase - start;
            if age < 0.0 { 0.0 } else { smooth(age / 0.045) * sq((1.0 - age / length).max(0.0)) }
        };
        let shape = match self.look.text("shape") {
            "heart" => bump(0.0, 0.3).max(0.75 * bump(0.24, 0.5)),
            "ramp" => smooth(phase / 0.03) * (1.0 - phase),
            _ => swell(at),
        };
        let seen = 1.0 - depth * (1.0 - shape);
        Sample { light: sq(seen), level: shape, turn: floor(at) as i64, ..Sample::default() }
    }

    /// Brightness of a moving head at `behind` it, negative ahead of it. The edges are as soft as the lights are far
    /// apart, or a narrow head would flicker on its way.
    fn head(&self, place: &Place, behind: f32, trail: f32) -> f32 {
        let (half, edge) = self.head_size(place);
        let edge_at = |from: f32| smooth((half + edge * 0.5 - from) / edge);
        let nose = edge_at(libm::fabsf(behind));
        if behind <= 0.0 || trail <= 0.0 {
            return nose;
        }
        nose.max(edge_at(0.0) * sq((1.0 - behind / (trail + half)).max(0.0)))
    }

    /// Half the width, and the length of the soft edge.
    fn head_size(&self, place: &Place) -> (f32, f32) {
        let width = self.n(N::Width).max(place.spacing);
        (width * 0.5, (self.n(N::Softness) * width * 1.4).max(place.spacing * 1.4))
    }

    fn eased(&self, v: f32) -> f32 {
        mix(v, smooth(v), self.n(N::Ease))
    }

    fn sweep(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let count = libm::roundf(self.n(N::Count)).max(1.0);
        let once = look.toggle("once");
        let turned = (look.direction == Direction::Back) != (look.toggle("counter") && place.part() == LedPart::Grip);
        let x = if turned { place.span - place.x } else { place.x };
        let mut best = Sample::default();
        let mut keep = |light: f32, turn: i64| {
            if light > best.light {
                best = Sample { light, level: libm::sqrtf(light), turn, ..Sample::default() };
            }
        };
        if place.looped && !once && look.direction != Direction::Bounce {
            let apart = place.span / count;
            let trail = self.n(N::Trail) * apart;
            let at = fract(cycle) as f32 * place.span;
            for j in 0..count as i64 {
                let behind = wrap(at - x + j as f32 * apart, place.span);
                let ahead = behind - place.span;
                keep(self.head(place, behind, trail).max(self.head(place, ahead, 0.0)), j);
            }
            return best;
        }
        let trail = self.n(N::Trail) * place.span;
        let (half, edge) = self.head_size(place);
        let rest = self.n(N::Rest).min(0.95);
        for j in 0..count as i64 {
            let own = cycle + j as f64 / count as f64;
            if once && !(0.0..1.0).contains(&cycle) {
                continue;
            }
            // With "once" the heads follow each other in the one pass.
            let phase =
                if once { cycle as f32 * (1.0 + (count - 1.0) * 0.25) - j as f32 * 0.25 } else { fract(own) as f32 };
            let phase = phase / (1.0 - rest);
            if !(0.0..=1.0).contains(&phase) {
                continue;
            }
            let turn = if look.direction == Direction::Bounce || count > 1.0 { j } else { floor(own) as i64 };
            if look.direction == Direction::Bounce {
                let way = 2.0 * place.span;
                let leg = libm::floorf(phase * 2.0).min(1.0);
                let at = (leg + self.eased(phase * 2.0 - leg)) * place.span;
                for visit in [x, way - x] {
                    let behind = wrap(at - visit, way);
                    keep(self.head(place, behind, trail).max(self.head(place, behind - way, 0.0)), turn);
                }
            } else {
                let before = half + edge * 0.5;
                let after = before.max(trail + half);
                if once {
                    let at = self.eased(phase) * (place.span + after);
                    keep(self.head(place, at - x, trail) * smooth(phase / 0.05), turn);
                } else {
                    let at = -before + self.eased(phase) * (place.span + before + after);
                    keep(self.head(place, at - x, trail), turn);
                }
            }
        }
        best
    }

    /// Calls `each` with the age in cycles, the strength and the number of every hit that may still show.
    fn hits(&self, band: Band, cycle: f64, longest: f64, mut each: impl FnMut(f64, f32, i64)) {
        let look = self.look;
        let late = self.cycle - cycle;
        let from = self.t - look.seconds_for(longest + late.max(0.0), self.t, self.grid);
        self.sound.hits(band, from.max(self.start - 1e-3), self.t, self.grid, |hit| {
            let age = look.cycles_between(hit.at, self.t, self.grid) - late;
            if age >= 0.0 {
                each(age, hit.strength, hit.index);
            }
        });
    }

    fn ripple(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let x = if look.direction == Direction::Back { place.span - place.x } else { place.x };
        let (half, edge) = self.head_size(place);
        let trail = self.n(N::Trail) * place.span;
        let way = place.span + (half + edge * 0.5).max(trail + half);
        let cross = self.n(N::Cross).max(0.05);
        let far = 1.0 - self.n(N::Fade) * (x / place.span).min(1.0);
        let mut best = Sample::default();
        let mut ring = |age: f64, strength: f32, turn: i64| {
            let p = age as f32 / cross;
            if !(0.0..1.0).contains(&p) {
                return;
            }
            // Fast at first, then slower, as a wave that loses force.
            let run = mix(p, 1.0 - sq(1.0 - p), self.n(N::Ease));
            // It is there with the beat: the first lights come on at once instead of waiting for the edge.
            let light = self.head(place, run * way - x, trail) * smooth(p / 0.04);
            let light = light * sq(far) * (0.35 + 0.65 * strength);
            if light > best.light {
                best = Sample { light, level: libm::sqrtf(light), turn, ..Sample::default() };
            }
        };
        match look.starts {
            Some(band) => self.hits(band, cycle, cross as f64, ring),
            None if look.text("starts") == "block" => ring(cycle, 1.0, 0),
            None => {
                let latest = floor(cycle) as i64;
                for turn in (0..=latest).rev().take(libm::ceilf(cross) as usize + 1) {
                    ring(cycle - turn as f64, 1.0, turn);
                }
            }
        }
        best
    }

    fn wave(&self, place: &Place, cycle: f64) -> Sample {
        let bands = libm::roundf(self.n(N::Bands)).max(1.0);
        let way = if self.look.direction == Direction::Back { -1.0 } else { 1.0 };
        let tilt = if place.part() == LedPart::Grip { self.n(N::Tilt) * 0.5 } else { 0.0 };
        let at = (bands * place.x + tilt) as f64 - way * cycle;
        // Sharper than the lights are apart would flicker.
        let softness = self.n(N::Softness).max((core::f32::consts::PI * bands * place.spacing).min(1.0)).max(0.05);
        let band = smooth((swell(at + 0.5) - 0.5) / softness + 0.5);
        let seen = 1.0 - self.n(N::Depth) * (1.0 - band);
        Sample { light: sq(seen), level: band, turn: floor(at + 0.5) as i64, ..Sample::default() }
    }

    fn fill(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let way = look.text("way");
        let once = look.toggle("once");
        let phase = if once { cycle.clamp(0.0, 1.0) } else { fract(cycle) } as f32;
        let hold = self.n(N::Hold).min(0.95);
        let run = (phase / (1.0 - hold)).min(1.0);
        let x = place.x;
        let soft = (self.n(N::Softness) * 0.6).max(place.spacing * 1.4) * place.span.min(1.0);
        let edge = |level: f32| -soft * 0.5 + level * (place.span + soft);
        let filled = |level: f32| smooth((edge(level) - x) / soft + 0.5);
        let steps = if look.text("steps") == "lights" { 8.0 } else { 0.0 };
        let stepped = |level: f32| {
            if steps == 0.0 {
                return level;
            }
            let at = level * steps;
            let whole = libm::floorf(at);
            (whole + smooth((at - whole) * 3.0)) / steps
        };
        let tip = self.n(N::Tip);
        let glow_at = |level: f32| {
            let d = (edge(level) - x) / (place.spacing * 1.5);
            libm::expf(-d * d)
        };
        // Nothing jumps when the cycle starts again.
        let back = if once { 1.0 } else { smooth((1.0 - phase) / 0.07) };
        let (light, level) = match way {
            "stack" => {
                const PIECES: usize = 6;
                let cost = |j: usize| 1.3 - j as f32 / PIECES as f32;
                let total: f32 = (0..PIECES).map(cost).sum();
                let mut left = run * total;
                let mut j = 0;
                while j + 1 < PIECES && left > cost(j) {
                    left -= cost(j);
                    j += 1;
                }
                let share = place.span / PIECES as f32;
                let fall = sq((left / cost(j)).min(1.0));
                let rest = (j as f32 + 0.5) * share;
                let start = place.span + share + place.spacing;
                let piece = self.head(place, x - mix(start, rest, fall), 0.0);
                let heap = if j == 0 { 0.0 } else { smooth((j as f32 * share - x) / place.spacing.min(share) + 0.5) };
                (heap.max(piece) * back, if piece > heap { 1.0 } else { heap * x / place.span })
            }
            _ => {
                let level = match way {
                    "empty" => 1.0 - run,
                    "both" => swell(run as f64 * 0.999_999),
                    _ => run,
                };
                let level = stepped(level);
                let glow = glow_at(level);
                let body = filled(level) * mix(1.0, 0.3 + 0.7 * glow, tip);
                let ends = match way {
                    "empty" if !once => smooth(phase / 0.07),
                    "both" | "empty" => 1.0,
                    _ => back,
                };
                (body * ends, mix(level, glow, tip))
            }
        };
        Sample { light, level, turn: floor(cycle) as i64, ..Sample::default() }
    }

    /// Which of four parts a light is in, in the order hits go round.
    fn quarter(place: &Place) -> i64 {
        match place.part() {
            LedPart::LeftKeys => 0,
            LedPart::Ring => 1,
            LedPart::Grip => 2,
            LedPart::RightKeys => 3,
        }
    }

    fn pulse(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let order = look.text("order");
        let (attack, fade) = (self.n(N::Attack).max(0.01), self.n(N::Fade).max(0.05));
        let delay = self.n(N::Spread) * place.x;
        let accent = self.n(N::Accent);
        let mut best = Sample::default();
        let mut hit = |beats: f32, strength: f32, turn: i64| {
            let lit = match order {
                "round" => turn.rem_euclid(4) == Self::quarter(place),
                "random" => hash(look.seed, turn, 11) as i64 % 4 == Self::quarter(place),
                "sides" => (turn.rem_euclid(2) == 0) == is_left(place.led as usize),
                _ => true,
            };
            let age = beats - delay;
            if age < 0.0 || !lit {
                return;
            }
            let shape = if age < attack { smooth(age / attack) } else { sq((1.0 - (age - attack) / fade).max(0.0)) };
            let light = shape * strength;
            if light > best.light {
                best = Sample { light, level: libm::sqrtf(shape), turn, ..Sample::default() };
            }
        };
        let longest = attack + fade + self.n(N::Spread);
        if let Some(band) = look.starts {
            // A cycle is four beats here too, so a hit lasts as long as one of the rhythm.
            self.hits(band, cycle, longest as f64 / 4.0, |age, strength, turn| {
                hit(age as f32 * 4.0, 0.35 + 0.65 * strength, turn);
            });
            return best;
        }
        let step = cycle * 16.0;
        let latest = floor(step + 1e-6) as i64;
        let per_cycle = look.rhythm.count_ones() as i64;
        // The stick that runs half a cycle later joins in at once.
        let earliest = (place.shift.min(0.0) * 16.0) as i64;
        for index in (earliest..=latest).rev().take(libm::ceilf(longest * 4.0) as usize + 1) {
            let place_in_row = index.rem_euclid(16) as u32;
            if look.rhythm >> place_in_row & 1 == 0 {
                continue;
            }
            let before = (look.rhythm & ((1u32 << place_in_row) - 1) as u16).count_ones() as i64;
            let loud = if place_in_row == 0 { 1.0 } else { 1.0 - accent * 0.8 };
            hit(((step - index as f64) / 4.0).max(0.0) as f32, loud, index.div_euclid(16) * per_cycle + before);
        }
        best
    }

    fn sparkle(&self, place: &Place, cycle: f64, density: f32) -> Sample {
        if self.n(N::Travel) != 0.0 {
            return self.drops(place, cycle, density);
        }
        let seed = self.look.seed;
        let rise = mix(0.08, 0.5, self.n(N::Softness));
        let each = 1.0 - libm::sqrtf(1.0 - density.clamp(0.0, 1.0));
        let mut best = Sample::default();
        for layer in 0..2 {
            let id = place.led as u32 + 32 * layer;
            let at = cycle + random(seed, id as i64, 1) as f64 * 7.0;
            let slot = floor(at) as i64;
            if random(seed, slot, id + 100) >= each {
                continue;
            }
            let length = 0.55 + 0.45 * random(seed, slot, id + 200);
            let age = fract(at) as f32 / length;
            let shape = if age < rise { smooth(age / rise) } else { sq((1.0 - (age - rise) / (1.0 - rise)).max(0.0)) };
            let light = shape * (0.4 + 0.6 * random(seed, slot, id + 300));
            if light > best.light {
                let pick = random(seed, slot, id + 400);
                best = Sample {
                    light,
                    level: libm::sqrtf(light),
                    turn: (pick * 997.0) as i64,
                    hue: (random(seed, slot, id + 500) - 0.5) * self.n(N::Variety),
                    color: None,
                };
            }
        }
        best
    }

    /// Sparks that run along the path, a few to each side of the stick.
    fn drops(&self, place: &Place, cycle: f64, density: f32) -> Sample {
        const LANES: u32 = 4;
        let travel = self.n(N::Travel);
        let speed = libm::fabsf(travel).max(0.1);
        let x = if travel < 0.0 { place.span - place.x } else { place.x };
        let side = is_left(place.led as usize) as u32;
        let seed = self.look.seed.wrapping_add(side * 977);
        let trail = 0.45 * self.n(N::Softness) + 0.15;
        let (half, edge) = self.head_size(place);
        let before = half + edge * 0.5;
        let way = place.span + before + trail + half;
        let mut best = Sample::default();
        for lane in 0..LANES {
            let at = cycle * speed as f64 + (lane as f32 / LANES as f32 + 0.2 * random(seed, lane as i64, 1)) as f64;
            let slot = floor(at) as i64;
            if random(seed, slot, lane + 100) >= density {
                continue;
            }
            // Drops gather speed on the way down, bubbles rise evenly.
            let run = fract(at) as f32;
            let run = if travel < 0.0 { mix(run, sq(run), 0.5) } else { run };
            let light = self.head(place, run * way - before - x, trail) * (0.5 + 0.5 * random(seed, slot, lane + 200));
            if light > best.light {
                best = Sample {
                    light,
                    level: libm::sqrtf(light),
                    turn: hash(seed, slot, lane + 300) as i64 % 997,
                    hue: (random(seed, slot, lane + 400) - 0.5) * self.n(N::Variety),
                    color: None,
                };
            }
        }
        best
    }

    fn flow(&self, place: &Place, cycle: f64) -> Sample {
        let seed = self.look.seed;
        let size = self.n(N::Scale).max(0.1) as f64;
        let lift = self.n(N::Lift) as f64 * cycle * 2.0;
        let [mx, my, _] = place.mm();
        let layer = if place.part() == LedPart::Grip { 0.4 } else { 0.0 };
        let (u, v) = if place.looped {
            let turn = (place.x as f64 - lift * 0.25) * core::f64::consts::TAU;
            (libm::sin(turn) * 0.75 / size, libm::cos(turn) * 0.75 / size)
        } else {
            let across = if self.look.path == Path::Across { my } else { mx };
            ((place.x as f64 * 2.0 - lift) / size, (across / 70.0) as f64 / size)
        };
        let roughness = self.n(N::Roughness);
        let texture = |seed: u32, detail: f32| {
            let mut sum = noise(seed, u, v, cycle + layer);
            let mut weight = 1.0;
            let mut total = 1.0;
            for octave in 1..3 {
                weight *= detail * 0.8;
                let f = (1u32 << octave) as f64;
                sum += weight * noise(seed + octave, u * f, v * f, cycle * f * 0.8 + layer);
                total += weight * 0.6;
            }
            0.5 + 0.75 * sum / total
        };
        let contrast = self.n(N::Contrast);
        let heat = self.n(N::Heat);
        let raw = texture(seed, roughness) + heat * (0.35 - 0.75 * place.x / place.span);
        let band = mix(1.0, 0.3, contrast);
        let shape = smooth((raw - 0.5) / band + 0.5);
        let other = texture(seed.wrapping_add(90), 0.0);
        let seen = mix(mix(0.55, 0.0, contrast.min(0.5) * 2.0), 1.0, shape);
        Sample {
            light: sq(seen),
            level: shape,
            turn: libm::floorf(other * 6.0) as i64,
            // Colours drift past each other on their own, so colour and brightness do not move as one.
            hue: if self.look.by == crate::model::ColorBy::Place { (other - 0.5) * 0.7 } else { 0.0 },
            color: None,
        }
    }

    fn turns(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let [_, y, _] = place.mm();
        let left = is_left(place.led as usize);
        let (own, parts) = match look.text("parts") {
            "sticks" => (place.right_stick as i64, 2),
            "quarters" => (Self::quarter(place), 4),
            "gripBase" => ((place.part() == LedPart::Grip) as i64, 2),
            "rows" => ((libm::floorf((y + 55.0) / 15.1) as i64).clamp(0, 3), 4),
            "pairs" => {
                let bearing =
                    crate::layout::layout().leds[place.led as usize].bearing.unwrap_or(y as f64 * 3.0 + 200.0);
                (floor(bearing / 90.0) as i64 & 1, 2)
            }
            _ => (!left as i64, 2),
        };
        let order = look.text("order");
        let steps = if order == "there" && parts > 2 { 2 * parts - 2 } else { parts };
        let part_at = |step: i64| -> i64 {
            let j = step.rem_euclid(steps);
            match order {
                "there" => {
                    if j < parts {
                        j
                    } else {
                        steps - j
                    }
                }
                "random" => {
                    // Never the same part twice in a row.
                    let pick = |s: i64| hash(look.seed, s, 5) as i64 % (parts - 1);
                    (0..=step.rem_euclid(64)).fold(0, |at, s| (at + 1 + pick(s)) % parts)
                }
                _ => j,
            }
        };
        let at = cycle * steps as f64;
        let edge = (self.n(N::Softness) * 1.2).max(0.04);
        let wide = self.n(N::Overlap) * 0.5;
        let flashes = libm::roundf(self.n(N::Flashes)).max(1.0);
        let step = floor(at) as i64;
        let mut light: f32 = 0.0;
        for candidate in step - 1..=step + 1 {
            if part_at(candidate) != own {
                continue;
            }
            let since = (at - candidate as f64) as f32;
            let window = smooth((since + wide) / edge + 0.5) * smooth((1.0 + wide - since) / edge + 0.5);
            let flash = if flashes > 1.0 {
                let f = fract((since * flashes) as f64) as f32;
                smooth(f / 0.08) * smooth((0.95 - f) / 0.5)
            } else {
                1.0
            };
            light = light.max(window * flash);
        }
        Sample { light, level: libm::sqrtf(light), turn: own, ..Sample::default() }
    }

    fn meter(&self, place: &Place, cycle: f64) -> Sample {
        let look = self.look;
        let band = match look.text("shows") {
            "bands" => match place.part() {
                LedPart::LeftKeys => 0,
                LedPart::Ring => 1,
                LedPart::RightKeys => 2,
                LedPart::Grip => 3,
            },
            "bass" => 0,
            "mid" => 1,
            "treble" => 2,
            _ => 3,
        };
        let Meter { now, peak } = self.levels[band];
        let x = place.x / place.span;
        let soft = place.spacing * 1.4;
        let bar = |x: f32, level: f32| smooth((level * (1.0 + soft) - soft * 0.5 - x) / soft + 0.5);
        let style = look.text("style");
        let from_middle = libm::fabsf(2.0 * x - 1.0);
        let mut light = match style {
            "brightness" => sq(now),
            // On a loop the middle is the side of the driver.
            "middle" => bar(from_middle, now),
            _ => bar(x, now),
        };
        let mut level = if style == "bar" { x } else { now };
        if look.toggle("peak") && style != "brightness" {
            let x = if style == "middle" { from_middle } else { x };
            let d = (x - peak) / place.spacing;
            let dot = libm::expf(-d * d * 2.0) * smooth(peak * 8.0);
            if dot > light {
                (light, level) = (dot, peak);
            }
        }
        let glitter = self.n(N::Glitter);
        if glitter > 0.0 {
            let spark = self.sparkle(place, cycle, 0.7);
            let light_of_spark = spark.light * glitter * smooth(self.levels[2].now * 1.6);
            if light_of_spark > light {
                (light, level) = (light_of_spark, 1.0);
            }
        }
        Sample { light, level, turn: band as i64, ..Sample::default() }
    }

    fn paint(&self, place: &Place, cycle: f64) -> Sample {
        let frames = &self.look.pictures;
        let count = frames.len() as i64;
        if count == 0 {
            return Sample::default();
        }
        let order = self.look.text("order");
        let steps = if order == "there" { (2 * count - 2).max(1) } else { count };
        let at = cycle * steps as f64;
        let step = floor(at) as i64;
        let frame = |step: i64| {
            let j = step.rem_euclid(steps);
            let j = match order {
                "back" => count - 1 - j,
                "there" if j >= count => steps - j,
                "random" => hash(self.look.seed, step, 7) as i64 % count,
                _ => j,
            };
            frames[j as usize].0[place.led as usize]
        };
        let blend = self.n(N::Blend);
        let share = (at - step as f64) as f32;
        let t = if blend > 0.0 { smooth((share - (1.0 - blend)) / blend) } else { 0.0 };
        let (from, to) = (frame(step), if t > 0.0 { frame(step + 1) } else { None });
        let light = mix(from.is_some() as u8 as f32, to.is_some() as u8 as f32, t);
        let color: Rgb = match (from, to) {
            (Some(a), Some(b)) => mix_rgb(a, b, t),
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => [0.0; 3],
        };
        Sample { light, level: light, turn: step, hue: 0.0, color: Some(color) }
    }
}
