//! A look ready to draw: names resolved, colours in tables, movements in reach.

use alloc::string::String;
use alloc::vec::Vec;

use crate::catalog::{ControlInput, catalog};
use crate::color::{Palette, Rgb, parse_hex};
use crate::layout::LEDS;
use crate::math::{fract, mix, swell};
use crate::model::*;
use crate::place::{Origin, Path, Place, Symmetry};
use crate::sound::Sound;

macro_rules! numbers {
    ($($name:ident = $id:literal),* $(,)?) => {
        /// Every control with a number. The order is the index into `Numbers`.
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub enum N { $($name),* }
        const IDS: &[&str] = &[$($id),*];
        pub type Numbers = [f32; IDS.len()];
    };
}

numbers! {
    Brightness = "brightness", Smallest = "smallest", StartAt = "startAt", Depth = "depth", Spread = "spread",
    Count = "count", Width = "width", Trail = "trail", Softness = "softness", Ease = "ease", Rest = "rest",
    Cross = "cross", Fade = "fade", Bands = "bands", Tilt = "tilt", Tip = "tip", Hold = "hold", Attack = "attack",
    Accent = "accent", Density = "density", Travel = "travel", Variety = "variety", Scale = "scale",
    Roughness = "roughness", Lift = "lift", Contrast = "contrast", Heat = "heat", Flashes = "flashes",
    Overlap = "overlap", Fall = "fall", Sensitivity = "sensitivity", Glitter = "glitter", Blend = "blend",
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Glow,
    Sweep,
    Ripple,
    Wave,
    Fill,
    Pulse,
    Sparkle,
    Flow,
    Turns,
    Meter,
    Paint,
    /// From a newer version: draws nothing.
    Unknown,
}

pub struct Picture(pub Vec<Option<Rgb>>);

pub struct CompiledLook {
    pub kind: Kind,
    pub seed: u32,
    pub rate: Rate,
    pub numbers: Numbers,
    moves: Vec<(usize, CompiledMove)>,
    rate_move: Option<Move>,
    /// Share of the cycles done at each step of the block, times the mean speed.
    speed_table: Vec<f32>,
    pub by: ColorBy,
    pub drift: f64,
    pub palette: Palette,
    texts: Vec<(&'static str, String)>,
    toggles: Vec<&'static str>,
    pub rhythm: u16,
    pub direction: Direction,
    pub starts: Option<Band>,
    pub pictures: Vec<Picture>,
    pub path: Path,
    pub symmetry: Symmetry,
    pub hide: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Back,
    Bounce,
}

struct CompiledMove {
    drive: Move,
}

/// The clock of one block at one moment.
#[derive(Clone, Copy)]
pub struct Moment {
    pub t: f64,
    /// Share of the block, in beats.
    pub u: f64,
    /// Beats since the block's first one.
    pub beats: f64,
}

fn shape_value(shape: Shape, points: Option<&[Point]>, u: f64) -> f32 {
    let v = u as f32;
    match shape {
        Shape::Up => v,
        Shape::Down => 1.0 - v,
        Shape::Swell => swell(u),
        Shape::Dip => 1.0 - swell(u),
        Shape::Steps => libm::floorf(v * 4.0).min(3.0) / 3.0,
        Shape::Own => {
            let points = points.unwrap_or(&[]);
            let next = points.iter().position(|p| p.at > u).unwrap_or(points.len());
            match (next.checked_sub(1).and_then(|i| points.get(i)), points.get(next)) {
                (Some(a), Some(b)) => mix(a.value as f32, b.value as f32, ((u - a.at) / (b.at - a.at)) as f32),
                (Some(p), None) | (None, Some(p)) => p.value as f32,
                (None, None) => v,
            }
        }
    }
}

impl CompiledMove {
    fn value(&self, at: &Moment, sound: &Sound, grid: &Grid) -> f32 {
        match &self.drive {
            Move::Shape { shape, from, to, points, every } => {
                let u = every.map_or(at.u.clamp(0.0, 1.0), |n| fract(at.beats / n));
                mix(*from as f32, *to as f32, shape_value(*shape, points.as_deref(), u))
            }
            Move::Music { band, from, to, smooth } => {
                mix(*from as f32, *to as f32, sound.smoothed(*band, at.t, *smooth, grid))
            }
        }
    }
}

/// Steps in the table of a moving speed, for each time it repeats.
const SPEED_STEPS: usize = 256;

impl CompiledLook {
    pub fn new(look: &Look, theme: &[Stop]) -> CompiledLook {
        let info = catalog().kinds.iter().find(|k| k.kind == look.kind);
        let mut numbers: Numbers = [0.0; IDS.len()];
        let mut texts = Vec::new();
        let mut toggles = Vec::new();
        for control in info.map_or(&[][..], |info| &info.controls) {
            let set = look.controls.get(&control.id);
            match (&control.input, set) {
                (ControlInput::Range { default, .. }, set) => {
                    let value = if let Some(Value::Number(v)) = set { *v } else { *default };
                    if let Some(index) = IDS.iter().position(|id| *id == control.id) {
                        numbers[index] = value as f32;
                    }
                }
                (ControlInput::Toggle { default }, set) => {
                    if let Some(Value::Toggle(true)) = set.or(default.then_some(&Value::Toggle(true))) {
                        toggles.push(control.id.as_str());
                    }
                }
                (ControlInput::Choice { default, .. } | ControlInput::Rhythm { default }, set) => {
                    let value = if let Some(Value::Text(v)) = set { v } else { default };
                    texts.push((control.id.as_str(), value.clone()));
                }
            }
        }
        let text = |id: &str| texts.iter().find(|(name, _)| *name == id).map_or("", |(_, value)| value.as_str());

        let moves = look.moves.iter().filter_map(|(id, drive)| {
            Some((IDS.iter().position(|known| known == id)?, CompiledMove { drive: drive.clone() }))
        });
        let origin = match text("origin") {
            "grip" => Origin::Grip,
            "leftKeys" => Origin::LeftKeys,
            "rightKeys" => Origin::RightKeys,
            _ => Origin::Ring,
        };
        let pictures = look
            .paint
            .iter()
            .flatten()
            .map(|frame| Picture((0..LEDS).map(|led| frame.get(led)?.as_deref().and_then(parse_hex)).collect()));
        CompiledLook {
            kind: match look.kind.as_str() {
                "glow" => Kind::Glow,
                "sweep" => Kind::Sweep,
                "ripple" => Kind::Ripple,
                "wave" => Kind::Wave,
                "fill" => Kind::Fill,
                "pulse" => Kind::Pulse,
                "sparkle" => Kind::Sparkle,
                "flow" => Kind::Flow,
                "turns" => Kind::Turns,
                "meter" => Kind::Meter,
                "paint" => Kind::Paint,
                _ => Kind::Unknown,
            },
            seed: look.seed,
            rate: look.rate,
            moves: moves.collect(),
            rate_move: look.moves.get("rate").cloned(),
            speed_table: Vec::new(),
            by: look.colors.by,
            drift: look.colors.drift,
            palette: Palette::new(look.colors.stops.as_deref().unwrap_or(theme)),
            rhythm: text("rhythm").bytes().take(16).enumerate().fold(0, |r, (i, b)| r | (((b == b'x') as u16) << i)),
            direction: match text("direction") {
                "back" => Direction::Back,
                "bounce" => Direction::Bounce,
                _ => Direction::Forward,
            },
            starts: match text("starts") {
                "bass" => Some(Band::Bass),
                "mid" => Some(Band::Mid),
                "treble" => Some(Band::Treble),
                _ => None,
            },
            pictures: pictures.collect(),
            path: match text("path") {
                "across" => Path::Across,
                "away" => Path::Away,
                "up" => Path::Up,
                "around" => Path::Around,
                _ => Path::Out(origin),
            },
            symmetry: match text("symmetry") {
                "mirror" => Symmetry::Mirror,
                "opposite" => Symmetry::Opposite,
                _ => Symmetry::Off,
            },
            hide: toggles.contains(&"hide"),
            numbers,
            texts,
            toggles,
        }
    }

    /// A moving speed needs the length of the block.
    pub fn fit_to(&mut self, block_beats: f64) {
        self.speed_table.clear();
        let Some(Move::Shape { shape, from, to, points, every }) = &self.rate_move else { return };
        let repeats = every.map_or(1.0, |n| (block_beats / n).max(1e-3));
        let steps = (SPEED_STEPS * libm::ceil(repeats.min(16.0)) as usize).max(1);
        let mut sum = 0.0;
        self.speed_table.push(0.0);
        for step in 0..steps {
            let place = (step as f64 + 0.5) / steps as f64 * repeats;
            let u = if every.is_some() { fract(place) } else { place };
            sum += mix(*from as f32, *to as f32, shape_value(*shape, points.as_deref(), u)) / steps as f32;
            self.speed_table.push(sum);
        }
    }

    pub fn text(&self, id: &str) -> &str {
        self.texts.iter().find(|(name, _)| *name == id).map_or("", |(_, value)| value.as_str())
    }

    pub fn toggle(&self, id: &str) -> bool {
        self.toggles.contains(&id)
    }

    /// Whether the picture depends on the place of a light, so that it can run from one stick into the other.
    pub fn has_path(&self) -> bool {
        match self.kind {
            Kind::Sweep | Kind::Ripple | Kind::Wave | Kind::Fill | Kind::Flow => true,
            Kind::Glow | Kind::Pulse => self.numbers[N::Spread as usize] != 0.0 || self.by == ColorBy::Place,
            _ => false,
        }
    }

    /// Cycles since the start of the block, at a steady speed.
    fn steady(&self, seconds: f64, beats: f64) -> f64 {
        match self.rate.per {
            Per::Beats => beats / self.rate.n,
            Per::Seconds => seconds / self.rate.n,
        }
    }

    pub fn cycles(&self, start: f64, end: f64, grid: &Grid, first_beat: f64, t: f64) -> f64 {
        let at = |t: f64| self.steady(t - start, grid.beat_at(t) - first_beat);
        let table = &self.speed_table;
        if table.is_empty() {
            return at(t);
        }
        let (from, to) = (at(start), at(end));
        if to - from < 1e-9 {
            return at(t);
        }
        let place = ((at(t) - from) / (to - from)).clamp(0.0, 1.0) * (table.len() - 1) as f64;
        let index = (place as usize).min(table.len() - 2);
        from + (to - from) * mix(table[index], table[index + 1], (place - index as f64) as f32) as f64
    }

    /// Cycles from one show time to a later one, at the steady speed.
    pub fn cycles_between(&self, from: f64, to: f64, grid: &Grid) -> f64 {
        self.steady(to - from, grid.beat_at(to) - grid.beat_at(from))
    }

    pub fn seconds_for(&self, cycles: f64, t: f64, grid: &Grid) -> f64 {
        match self.rate.per {
            Per::Seconds => cycles * self.rate.n,
            Per::Beats => t - grid.time_of_beat(grid.beat_at(t) - cycles * self.rate.n),
        }
    }

    pub fn numbers_at(&self, at: &Moment, sound: &Sound, grid: &Grid) -> Numbers {
        let mut numbers = self.numbers;
        for (index, drive) in &self.moves {
            numbers[*index] = drive.value(at, sound, grid);
        }
        numbers
    }

    /// `turn` picks a stop, `level` is the unlimited brightness of the shape, `shift` moves the colour along.
    pub fn color(&self, place: &Place, cycle: f64, sample: &Sample) -> Rgb {
        let drift = self.drift * cycle + sample.hue as f64;
        match self.by {
            ColorBy::Turn if drift == 0.0 => self.palette.stop(sample.turn),
            ColorBy::Turn => self.palette.round(sample.turn as f64 / self.palette.len() as f64 + drift),
            ColorBy::Level if drift == 0.0 => self.palette.open(sample.level),
            ColorBy::Level => self.palette.round(sample.level as f64 * 0.999 + drift),
            ColorBy::Place => {
                let at = (place.x / place.span) as f64;
                if drift == 0.0 && !place.looped {
                    self.palette.open(at as f32)
                } else {
                    self.palette.round(at + drift)
                }
            }
            ColorBy::Time => {
                let once = self.kind == Kind::Fill || self.toggle("once");
                if once { self.palette.open(fract(cycle) as f32) } else { self.palette.round(cycle + drift) }
            }
        }
    }
}

/// What a pattern says about one light.
#[derive(Clone, Copy, Default)]
pub struct Sample {
    /// 0..1, linear light.
    pub light: f32,
    /// 0..1, for colour by brightness.
    pub level: f32,
    /// Counts comets, hits, parts or cycles, for colour by turn.
    pub turn: i64,
    pub hue: f32,
    /// Painted colours do not come from the palette.
    pub color: Option<Rgb>,
}
