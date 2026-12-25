//! Everything in a show besides light: the screens of the sticks, the big displays, and the files they need.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use once_cell::race::OnceBox;
use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

use crate::model::{Id, On, Seconds, Value};

/// The 128 x 64 screens of the sticks. The menu of the stick shows wherever nothing plays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Screens {
    /// Most pictures a second, for clips without a cap of their own. 1 to 60. Null: up to the player.
    pub fps_cap: Option<f64>,
    /// Bottom first, up to 4. The highest one with a block for a stick is what that stick shows.
    pub tracks: Vec<ScreenTrack>,
    pub clips: Vec<ScreenClip>,
    /// Layouts for editing. A player only needs the clips made from them.
    pub scenes: Vec<Scene>,
    /// The image library of the show.
    pub images: Vec<ScreenImage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ScreenTrack {
    pub id: Id,
    pub name: String,
    pub muted: bool,
    /// In order of time, and never two at once.
    pub blocks: Vec<ScreenBlock>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ScreenBlock {
    pub id: Id,
    pub start: Seconds,
    pub end: Seconds,
    pub on: On,
    /// In `screens.clips`.
    pub clip: Id,
    /// What the right stick shows instead. Null: the same as the left.
    pub clip_right: Option<Id>,
    /// The part of the clip to play, in seconds of the clip. `to` null: until its end.
    pub from: Seconds,
    pub to: Option<Seconds>,
    pub after: After,
    /// For `clip_right`. Null: as on the left.
    pub from_right: Option<Seconds>,
    pub after_right: Option<After>,
    /// Keeps its beats when the grid changes.
    pub snapped: bool,
    /// Made by "Make me a show" and not edited since.
    pub auto: bool,
}

/// What a block does when its part of the clip or video is over before the block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum After {
    Loop,
    /// The last picture stays.
    Hold,
    /// Nothing: the menu on a stick, black on a display.
    Stop,
}

/// Finished pictures, one bit a pixel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ScreenClip {
    pub id: Id,
    pub name: String,
    /// Base64 of a packed clip, see screen/FORMAT.md. Its own loop and cap do not count in a show.
    pub data: String,
    /// Most pictures a second. 1 to 60. Null: as `screens.fpsCap`.
    pub fps_cap: Option<f64>,
    /// For making it again. Null: not known.
    pub made: Option<Made>,
}

/// How a clip was made. `options` and `clip` belong to the editor and are kept as they are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "kebab-case")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Made {
    File {
        /// A bare file name, never a path.
        name: String,
        /// In `media`, when the show also holds the file.
        media: Option<Id>,
        /// Where reading of the file began.
        from: Seconds,
        /// `ScreenOptions` of src/shows/screen.
        #[cfg_attr(feature = "ts", ts(type = "unknown"))]
        options: serde_json::Value,
    },
    BuiltIn {
        /// `GeneratedClip` of src/shows/screen.
        #[cfg_attr(feature = "ts", ts(type = "unknown"))]
        clip: serde_json::Value,
        fps: f64,
        #[serde(rename = "loop")]
        looped: bool,
    },
    Scene {
        /// In `screens.scenes`.
        scene: Id,
        side: SceneSide,
        /// The show time of its first picture. Pictures that follow the beat are only right there.
        at: Seconds,
        /// Tells whether the scene, its images or the music changed since. Made by the editor.
        key: String,
    },
}

/// Which picture of a scene a clip holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum SceneSide {
    Both,
    Left,
    Right,
}

/// Images, text and built-in clips, placed and moving. Never drawn by a player.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Scene {
    pub id: Id,
    pub name: String,
    /// 0.1 to 300.
    pub seconds: Seconds,
    /// 1 to 30.
    pub fps: f64,
    pub stage: SceneStage,
    pub invert: bool,
    /// Bottom first, up to 32.
    pub items: Vec<SceneItem>,
    /// For everything random.
    pub seed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum SceneStage {
    /// One picture for both sticks.
    Same,
    /// `on` of each item says where it is.
    Separate,
    /// One stage of 256 x 64: 0 to 127 is the left stick, 128 to 255 the right one.
    Wide,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct SceneItem {
    /// Unique in its scene.
    pub id: Id,
    /// `image`, `text` or `clip`. One that this version does not know stays in the file.
    #[cfg_attr(feature = "ts", ts(type = "'image' | 'text' | 'clip'"))]
    pub kind: String,
    pub on: On,
    /// With kind `image`: in `screens.images`.
    pub image: Option<Id>,
    /// The middle of the item in pixels, from the top left of the stage. -1024 to 1024.
    pub x: f64,
    pub y: f64,
    /// 0.05 to 32.
    pub scale: f64,
    /// Degrees clockwise, -360 to 360.
    pub turn: f64,
    pub paint: ScenePaint,
    /// When it is there, in seconds of the scene. `end` null: until the end.
    pub start: Seconds,
    pub end: Option<Seconds>,
    /// The words, the kind of clip, sizes. The names belong to src/shows/graphics.
    pub controls: BTreeMap<String, Value>,
    /// Up to 4, all at once.
    pub motions: Vec<Motion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum ScenePaint {
    /// Lit and dark pixels cover what is below.
    Cover,
    /// Only the lit pixels are drawn.
    Light,
    /// Lit pixels turn dark.
    Cut,
    /// Lit pixels turn what is below around.
    Flip,
}

/// A movement preset. Kinds and controls belong to src/shows/graphics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Motion {
    pub kind: String,
    pub controls: BTreeMap<String, Value>,
}

/// An image as the screens can show it, with the original beside it when there is one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ScreenImage {
    pub id: Id,
    pub name: String,
    /// The original, in `media`. Null: a built-in one, or it was not kept.
    pub media: Option<Id>,
    /// 1 to 256 each.
    pub width: u32,
    pub height: u32,
    /// Base64, a bit for every lit pixel. Rows from the top, each filled up to whole bytes, leftmost pixel in bit 0.
    pub light: String,
    /// The same for every pixel that is there at all. Null: all of them.
    pub cover: Option<String>,
    /// How it was converted. The names belong to src/shows/graphics.
    pub controls: BTreeMap<String, Value>,
}

/// A file the show needs and does not hold: a video for the displays, or the original of an image.
/// It is found by its SHA-256, in a package or in the store of the editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct MediaFile {
    pub id: Id,
    pub kind: MediaKind,
    /// A bare file name, never a path.
    pub name: String,
    /// Bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// 64 hex digits, lower case.
    pub sha256: String,
    /// With kind `video`. Null: could not be read.
    pub video: Option<VideoInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum MediaKind {
    Video,
    Image,
}

/// What the container says about a video. Null: it does not say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct VideoInfo {
    /// `h264`, `hevc`, or another name in lower case.
    pub codec: String,
    /// In words, such as `High` or `Main 10`.
    pub profile: Option<String>,
    /// As it is shown, with any rotation applied.
    pub width: u32,
    pub height: u32,
    /// Pictures a second. The average when the rate varies.
    pub fps: Option<f64>,
    pub constant_fps: Option<bool>,
    pub bit_depth: Option<u32>,
    /// `4:2:0`, `4:2:2` or `4:4:4`.
    pub chroma: Option<String>,
    /// Bits a second.
    pub bitrate: Option<f64>,
    pub duration: Seconds,
    pub sound: bool,
}

/// The videos of one big display. A display without a track is left alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct DisplayTrack {
    /// In the table of `displays()`, and only once in a show.
    #[cfg_attr(feature = "ts", ts(type = "DisplayId"))]
    pub display: String,
    pub muted: bool,
    /// In order of time, and never two at once.
    pub blocks: Vec<VideoBlock>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct VideoBlock {
    pub id: Id,
    pub start: Seconds,
    pub end: Seconds,
    /// In `media`.
    pub media: Id,
    /// The part of the video to play, in seconds of the video. `to` null: until its end.
    pub from: Seconds,
    pub to: Option<Seconds>,
    pub after: After,
    /// 0 to 1, of the sound of the video.
    pub volume: f64,
    pub fit: VideoFit,
    /// With `fill`: the part that stays in view, 0 to 1 each way.
    pub focus: Focus,
    /// From and to black, and silence.
    pub fade_in: Seconds,
    pub fade_out: Seconds,
    /// Keeps its beats when the grid changes.
    pub snapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum VideoFit {
    /// All of it, with black bars.
    Whole,
    /// The whole display, with the edges cut off.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Focus {
    pub x: f64,
    pub y: f64,
}

/// A big display, as videos should be made for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Display {
    #[cfg_attr(feature = "ts", ts(type = "DisplayId"))]
    pub id: String,
    pub name: String,
    /// Pixels, the way up it is mounted.
    pub width: u32,
    pub height: u32,
    /// Pictures a second.
    pub refresh: u32,
    /// False: assumed.
    pub refresh_known: bool,
    pub touch: bool,
    /// Pictures that stand still for long can burn in.
    pub oled: bool,
}

/// data/displays.json, the only place with sizes of displays.
pub fn displays() -> &'static [Display] {
    static DISPLAYS: OnceBox<Vec<Display>> = OnceBox::new();
    DISPLAYS.get_or_init(|| {
        let displays = serde_json::from_str(include_str!("../data/displays.json"));
        Box::new(displays.expect("data/displays.json is checked by the tests"))
    })
}

/// `manifest.json` of a package: every other file in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Manifest {
    #[cfg_attr(feature = "ts", ts(type = "'flightstick-package'"))]
    pub format: String,
    #[cfg_attr(feature = "ts", ts(type = "1"))]
    pub version: u32,
    pub files: Vec<PackageFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct PackageFile {
    /// Inside the package, with `/` between folders.
    pub path: String,
    pub role: FileRole,
    /// With `video` and `image`: in `media` of the show.
    pub media: Option<Id>,
    /// Bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// 64 hex digits, lower case.
    pub sha256: String,
    /// With `video`: the same as in the show, so that a player can refuse it before opening the show.
    pub video: Option<VideoInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum FileRole {
    Show,
    Song,
    Video,
    Image,
}
