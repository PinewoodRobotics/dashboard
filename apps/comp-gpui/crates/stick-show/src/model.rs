use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

use crate::media::{DisplayTrack, MediaFile, Screens};

/// Seconds from the start of the show.
pub type Seconds = f64;
/// `#rrggbb`, sRGB, lower case.
pub type Hex = String;
/// `[a-z0-9]{8}`, unique in the file.
pub type Id = String;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Show {
    #[cfg_attr(feature = "ts", ts(type = "'flightstick-show'"))]
    pub format: String,
    #[cfg_attr(feature = "ts", ts(type = "2"))]
    pub version: u32,
    /// UUID.
    pub id: String,
    pub title: String,
    /// 1 to 1800.
    pub length: Seconds,
    /// The LED table the show was made for.
    #[cfg_attr(feature = "ts", ts(type = "'flightstick-1'"))]
    pub layout: String,
    /// 0 to 1, linear light.
    pub brightness: f64,
    pub flash_guard: bool,
    /// For blocks whose own link is null.
    pub link: Link,
    pub theme: Vec<Stop>,
    pub grid: Grid,
    pub music: Option<Music>,
    /// The lights. Bottom layer first, 1 to 8.
    pub tracks: Vec<Track>,
    pub screens: Screens,
    /// One track for each big display that takes part.
    pub displays: Vec<DisplayTrack>,
    /// Files the show needs. They travel in a package, not in here.
    pub media: Vec<MediaFile>,
    pub poster_at: Seconds,
}

/// What the right stick shows, compared with the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Link {
    Match,
    Mirror,
    Opposite,
    Separate,
    Travel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Stop {
    /// 0 to 1.
    pub at: f64,
    pub color: Hex,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Grid {
    /// One or more, both fields rising. Beat 0 is the first beat of a bar.
    pub anchors: Vec<Anchor>,
    /// The tempo when there is one anchor.
    pub bpm: f64,
    /// 2 to 7.
    pub beats_per_bar: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Anchor {
    pub at: Seconds,
    pub beat: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub muted: bool,
    pub solo: bool,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Block {
    pub id: Id,
    pub start: Seconds,
    pub end: Seconds,
    pub look: Look,
    /// Only with link `separate`.
    pub look_right: Option<Look>,
    pub on: On,
    /// Null: as the show.
    pub link: Option<Link>,
    pub target: Target,
    pub blend: Blend,
    pub fade_in: Seconds,
    pub fade_out: Seconds,
    /// Keeps its beats when the grid changes.
    pub snapped: bool,
    /// Made by "Make me a show" and not edited since.
    pub auto: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum On {
    Both,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Blend {
    Over,
    Add,
    Max,
    Shade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Part {
    Grip,
    Ring,
    LeftKeys,
    RightKeys,
    LeftHalf,
    RightHalf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Target {
    All,
    /// `each`: every part runs its own copy of the pattern.
    Parts {
        parts: Vec<Part>,
        each: bool,
    },
    /// 0 to 23, rising.
    Leds {
        leds: Vec<u8>,
    },
}

/// One pattern with all its settings. A block holds its own copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Look {
    /// A kind this version does not know stays in the file and renders nothing.
    #[cfg_attr(feature = "ts", ts(type = "Kind"))]
    pub kind: String,
    /// The drawing rules this look was made with.
    pub rev: u32,
    pub name: String,
    /// Where it came from. For the name and picture only.
    pub preset: Option<String>,
    pub rate: Rate,
    pub colors: Colors,
    /// By control id from the catalogue. Missing ones take the default.
    pub controls: BTreeMap<String, Value>,
    /// By control id, and `rate`.
    pub moves: BTreeMap<String, Move>,
    /// Only with kind `paint`: 1 to 32 frames of 24 colours, null where nothing is painted.
    pub paint: Option<Vec<Vec<Option<Hex>>>>,
    pub seed: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Value {
    Toggle(bool),
    Number(f64),
    Text(String),
}

/// One cycle takes `n` beats or seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Rate {
    pub per: Per,
    pub n: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Per {
    Beats,
    Seconds,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Colors {
    /// 1 to 6. Null: the theme of the show.
    pub stops: Option<Vec<Stop>>,
    pub by: ColorBy,
    /// Palette lengths per cycle, -1 to 1.
    pub drift: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum ColorBy {
    Place,
    Time,
    Level,
    Turn,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Move {
    Shape {
        shape: Shape,
        from: f64,
        to: f64,
        /// With shape `own`: 2 to 8, both fields 0 to 1.
        points: Option<Vec<Point>>,
        /// Beats. Null: once over the block.
        every: Option<f64>,
    },
    Music {
        band: Band,
        from: f64,
        to: f64,
        smooth: Seconds,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Shape {
    Up,
    Down,
    Swell,
    Dip,
    Steps,
    Own,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Point {
    pub at: f64,
    pub value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Band {
    Bass,
    Mid,
    Treble,
    Level,
}

/// What the analysis found, in audio time. `offset_ms` lines it up with the show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Music {
    pub file: MusicFile,
    /// Audio position = show time * 1000 + offset_ms.
    pub offset_ms: f64,
    pub sections: Vec<Section>,
    pub envelopes: Envelopes,
    pub hits: Hits,
    pub confidence: Confidence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct MusicFile {
    /// A bare file name, never a path.
    pub name: String,
    /// 64 hex digits, lower case.
    pub sha256: String,
    pub duration: Seconds,
    pub bundled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Section {
    /// Show time.
    pub start: Seconds,
    pub kind: SectionKind,
    pub name: String,
    /// The same letter means similar music.
    pub letter: String,
    /// 0 to 1.
    pub energy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum SectionKind {
    Intro,
    Verse,
    Build,
    Drop,
    Chorus,
    Break,
    Outro,
}

/// Base64, one byte a sample.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Envelopes {
    /// Samples a second.
    #[cfg_attr(feature = "ts", ts(type = "50"))]
    pub rate: u32,
    pub level: String,
    pub bass: String,
    pub mid: String,
    pub treble: String,
}

/// Flat lists: ms, strength 0 to 100, ms, strength, ...
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Hits {
    pub bass: Vec<f64>,
    pub mid: Vec<f64>,
    pub treble: Vec<f64>,
}

/// 0 to 1 each.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Confidence {
    pub tempo: f64,
    pub downbeat: f64,
    pub sections: f64,
}

/// One saved look without a place on the timeline: `.lightpattern.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Pattern {
    #[cfg_attr(feature = "ts", ts(type = "'flightstick-pattern'"))]
    pub format: String,
    #[cfg_attr(feature = "ts", ts(type = "1"))]
    pub version: u32,
    pub look: Look,
    pub look_right: Option<Look>,
    pub target: Target,
    pub link: Option<Link>,
    pub blend: Blend,
}
