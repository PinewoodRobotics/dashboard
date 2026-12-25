use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::color::{Rgb, fit, mix_rgb, scale};
use crate::cues::Cues;
use crate::guard::FlashGuard;
use crate::layout::LEDS;
use crate::look::{CompiledLook, Kind, Moment, N};
use crate::math::{mix, round_to, smooth};
use crate::model::*;
use crate::patterns::Scene;
use crate::place::{Place, Places, mirror, places, travel};
use crate::sound::Sound;

pub type StickFrame = [Rgb; LEDS];

/// Linear light, 0..=1. A stick that does not exist stays black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub left: StickFrame,
    pub right: StickFrame,
}

impl Frame {
    pub const BLACK: Frame = Frame { left: [[0.0; 3]; LEDS], right: [[0.0; 3]; LEDS] };

    pub(crate) fn zip(&self, other: &Frame, mix: impl Fn(Rgb, Rgb) -> Rgb) -> Frame {
        let stick = |a: &StickFrame, b: &StickFrame| core::array::from_fn(|led| mix(a[led], b[led]));
        Frame { left: stick(&self.left, &other.left), right: stick(&self.right, &other.right) }
    }
}

/// The sticks that are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sticks {
    Both,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// Softens fast flashing unless the show says not to.
    AsShow,
    On,
}

/// Draws a show at any time, in any order.
pub struct Player {
    pub(crate) sticks: Sticks,
    guard: Guard,
    scene: Stage,
    flash: FlashGuard,
    pub(crate) cues: Cues,
}

impl Player {
    pub fn new(show: &Show, sticks: Sticks, guard: Guard) -> Player {
        Player {
            sticks,
            guard,
            scene: Stage::new(show, sticks, Stage { sound: Sound::new(show.music.as_ref()), ..Stage::settings(show) }),
            flash: FlashGuard::default(),
            cues: Cues::new(show),
        }
    }

    /// The same show time always gives the same picture. `&mut` is only for a cache.
    pub fn frame(&mut self, seconds: f64) -> Frame {
        if self.scene.flash_guard || self.guard == Guard::On {
            self.flash.frame(&self.scene, seconds)
        } else {
            self.scene.frame(seconds)
        }
    }

    pub fn length(&self) -> f64 {
        self.scene.length
    }

    /// Changes the show but keeps the music and the pictures of the clips. For these there are `set_music` and `set_clip`.
    pub fn update(&mut self, show: &Show) {
        let empty = Stage { tracks: Vec::new(), sound: Sound::new(None), ..Stage::settings(show) };
        self.scene = Stage::new(show, self.sticks, core::mem::replace(&mut self.scene, empty));
        self.flash.clear();
        self.cues.update(show);
    }

    pub fn set_music(&mut self, music: Option<&Music>) {
        self.scene.sound = Sound::new(music);
        self.flash.clear();
    }

    /// Cycles a block has run at a show time.
    pub fn phase(&self, block: &str, seconds: f64) -> Option<f64> {
        let block = self.scene.tracks.iter().flatten().find(|b| b.source.id == block)?;
        Some(block.cycle(&block.looks[0], &self.scene.grid, seconds))
    }

    /// Whether the flash guard changes the picture at a show time.
    pub fn is_guarded(&mut self, seconds: f64) -> bool {
        (self.scene.flash_guard || self.guard == Guard::On) && self.flash.strength(&self.scene, seconds) < 1.0
    }

    /// One look over a block of its own, on the left stick, without the show around it.
    pub fn look_at(&self, sketch: &Sketch, seconds: f64) -> StickFrame {
        let mut below = Frame::BLACK;
        sketch.0.draw(&mut below, 1.0, seconds, &self.scene.grid, &self.scene.sound);
        below.left.map(fit)
    }

    /// A block for `look_at`.
    pub fn sketch(&self, look: &Look, target: &Target, start: f64, end: f64) -> Sketch {
        let block = Block {
            id: String::new(),
            start,
            end,
            look: look.clone(),
            look_right: None,
            on: On::Both,
            link: Some(Link::Match),
            target: target.clone(),
            blend: Blend::Over,
            fade_in: 0.0,
            fade_out: 0.0,
            snapped: false,
            auto: false,
        };
        Sketch(ReadyBlock::new(&block, Link::Match, &self.scene.theme, &self.scene.grid, Sticks::Left))
    }
}

pub struct Sketch(ReadyBlock);

/// A show ready to draw, without the flash guard.
pub struct Stage {
    pub length: f64,
    brightness: f32,
    flash_guard: bool,
    link: Link,
    grid: Grid,
    theme: Vec<Stop>,
    sound: Sound,
    tracks: Vec<Vec<ReadyBlock>>,
}

struct ReadyBlock {
    /// What this was made from.
    source: Block,
    start: f64,
    end: f64,
    /// The first beat, on a quarter beat, so that patterns stay on the grid when the start is a little off.
    first_beat: f64,
    beats: f64,
    fade_in: f64,
    fade_out: f64,
    blend: Blend,
    /// One, or the left and the right one.
    looks: Vec<CompiledLook>,
    sticks: [Option<Places>; 2],
}

impl Stage {
    /// The show without its tracks and its music.
    fn settings(show: &Show) -> Stage {
        Stage {
            length: show.length,
            brightness: show.brightness as f32,
            flash_guard: show.flash_guard,
            link: show.link,
            grid: show.grid.clone(),
            theme: show.theme.clone(),
            sound: Sound::new(None),
            tracks: Vec::new(),
        }
    }

    /// Keeps the music of the stage before, and the blocks that did not change.
    fn new(show: &Show, sticks: Sticks, before: Stage) -> Stage {
        let mut stage = Stage::settings(show);
        stage.sound = before.sound;
        let same = before.link == stage.link && before.grid == stage.grid && before.theme == stage.theme;
        let mut ready: BTreeMap<String, ReadyBlock> = if same {
            before.tracks.into_iter().flatten().map(|b| (b.source.id.clone(), b)).collect()
        } else {
            BTreeMap::new()
        };
        let solo = show.tracks.iter().any(|t| t.solo);
        for track in show.tracks.iter().filter(|t| if solo { t.solo } else { !t.muted }) {
            let mut blocks: Vec<_> = track
                .blocks
                .iter()
                .map(|block| match ready.remove(&block.id) {
                    Some(known) if known.source == *block => known,
                    _ => ReadyBlock::new(block, show.link, &show.theme, &show.grid, sticks),
                })
                .collect();
            blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
            stage.tracks.push(blocks);
        }
        stage
    }

    pub fn frame(&self, seconds: f64) -> Frame {
        let mut picture = Frame::BLACK;
        if !(0.0..self.length).contains(&seconds) {
            return picture;
        }
        for track in &self.tracks {
            self.draw_track(track, &mut picture, seconds);
        }
        let finish = |rgb: Rgb| fit(scale(rgb, self.brightness));
        Frame { left: picture.left.map(finish), right: picture.right.map(finish) }
    }

    /// Two blocks that overlap are each drawn over what is below, then mixed.
    fn draw_track(&self, track: &[ReadyBlock], picture: &mut Frame, seconds: f64) {
        let end = track.partition_point(|b| b.start <= seconds);
        let mut playing = track[..end].iter().rev().filter(|b| seconds < b.end);
        let (Some(upper), lower) = (playing.next(), playing.next()) else { return };
        let Some(lower) = lower else {
            upper.draw(picture, upper.fade(seconds), seconds, &self.grid, &self.sound);
            return;
        };
        let mut first = *picture;
        lower.draw(&mut first, lower.fade(seconds), seconds, &self.grid, &self.sound);
        // A block inside another covers it, with its own fades.
        let inside = upper.end <= lower.end;
        let crossed = (seconds - upper.start) / (lower.end - upper.start);
        let (fade, share) =
            if inside { (1.0, upper.fade(seconds)) } else { (upper.fade(seconds), smooth(crossed as f32)) };
        upper.draw(picture, fade, seconds, &self.grid, &self.sound);
        *picture = first.zip(picture, |a, b| mix_rgb(a, b, share));
    }
}

impl ReadyBlock {
    fn new(block: &Block, show_link: Link, theme: &[Stop], grid: &Grid, sticks: Sticks) -> ReadyBlock {
        let both = sticks == Sticks::Both;
        let link = match block.link.unwrap_or(show_link) {
            Link::Travel | Link::Opposite if !both || block.on != On::Both => Link::Match,
            link => link,
        };
        let beats = grid.beat_at(block.end) - grid.beat_at(block.start);
        let compile = |look: &Look| {
            let mut look = CompiledLook::new(look, theme);
            look.fit_to(beats);
            look
        };
        let mut looks = alloc::vec![compile(&block.look)];
        if let (Link::Separate, Some(right)) = (link, &block.look_right) {
            looks.push(compile(right));
        }
        let shows = |right: bool| match (sticks, block.on) {
            (Sticks::Left, _) => !right,
            (Sticks::Right, _) => right,
            (Sticks::Both, On::Left) => !right,
            (Sticks::Both, On::Right) => right,
            (Sticks::Both, On::Both) => true,
        };
        let sticks = [false, true].map(|right| {
            shows(right).then(|| {
                let look = if right { looks.last() } else { looks.first() }.unwrap_or(&looks[0]);
                stick_places(look, &block.target, link, right)
            })
        });
        ReadyBlock {
            source: block.clone(),
            start: block.start,
            end: block.end,
            first_beat: round_to(grid.beat_at(block.start), 0.25),
            beats,
            fade_in: block.fade_in,
            fade_out: block.fade_out,
            blend: block.blend,
            looks,
            sticks,
        }
    }

    fn cycle(&self, look: &CompiledLook, grid: &Grid, seconds: f64) -> f64 {
        look.cycles(self.start, self.end, grid, self.first_beat, seconds)
    }

    fn fade(&self, seconds: f64) -> f32 {
        let ramp = |since: f64, length: f64| if length > 0.0 { smooth((since / length) as f32) } else { 1.0 };
        ramp(seconds - self.start, self.fade_in) * ramp(self.end - seconds, self.fade_out)
    }

    fn draw(&self, picture: &mut Frame, fade: f32, seconds: f64, grid: &Grid, sound: &Sound) {
        let beats = grid.beat_at(seconds) - self.first_beat;
        let moment = Moment { t: seconds, u: if self.beats > 0.0 { beats / self.beats } else { 0.0 }, beats };
        let scenes: Vec<Scene> = self
            .looks
            .iter()
            .map(|look| {
                let numbers = look.numbers_at(&moment, sound, grid);
                let cycle = self.cycle(look, grid, seconds) + numbers[N::StartAt as usize] as f64;
                Scene::new(look, numbers, cycle, self.start, seconds, sound, grid)
            })
            .collect();
        let (Some(left), Some(right)) = (scenes.first(), scenes.last()) else { return };
        if left.look.kind == Kind::Unknown {
            return;
        }
        for (stick, places, scene) in
            [(&mut picture.left, &self.sticks[0], left), (&mut picture.right, &self.sticks[1], right)]
        {
            let Some(places) = places else { continue };
            for (below, place) in stick.iter_mut().zip(places).filter(|(_, place)| place.on) {
                *below = self.combine(*below, scene, place, fade);
            }
        }
    }

    fn combine(&self, below: Rgb, scene: &Scene, place: &Place, fade: f32) -> Rgb {
        let sample = scene.sample(place);
        let brightness = scene.numbers[N::Brightness as usize];
        let light = sample.light;
        let color = sample.color.unwrap_or_else(|| scene.look.color(place, scene.cycle + place.shift as f64, &sample));
        let own = scale(color, brightness * light * fade);
        match self.blend {
            Blend::Over => {
                let cover = if scene.look.hide { 1.0 } else { light };
                core::array::from_fn(|c| below[c] * (1.0 - fade * cover) + own[c])
            }
            Blend::Add => core::array::from_fn(|c| below[c] + own[c]),
            Blend::Max => core::array::from_fn(|c| below[c].max(own[c])),
            Blend::Shade => scale(below, mix(1.0, light * brightness, fade)),
        }
    }
}

fn stick_places(look: &CompiledLook, target: &Target, link: Link, right: bool) -> Places {
    let split = look.kind == Kind::Meter && look.text("shows") == "bands";
    let left = places(target, look.path, look.symmetry, split);
    let mut own = match link {
        Link::Travel if look.has_path() => travel(&left, right),
        Link::Mirror if right => core::array::from_fn(|led| left[mirror(led)]),
        _ => left,
    };
    for place in &mut own {
        place.right_stick = right;
        place.shift -= match link {
            Link::Opposite if right => 0.5,
            Link::Travel if right && !look.has_path() => 0.25,
            _ => 0.0,
        };
    }
    own
}
