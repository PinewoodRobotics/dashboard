//! What the screens of the sticks and the big displays show at a time.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::Serialize;
#[cfg(feature = "ts")]
use ts_rs::TS;

use crate::Sticks;
use crate::clip::{Clip, ScreenPicture};
use crate::math::{floor, smooth};
use crate::media::*;
use crate::model::{Id, On, Seconds, Show};

/// Keeps a time that lies on the start of a picture from falling just before it.
const NUDGE: f64 = 1e-6;

/// `None`: nothing plays, so the menu of the stick shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenFrame {
    pub left: Option<ScreenPicture>,
    pub right: Option<ScreenPicture>,
}

/// One big display that has a track which is not muted.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct DisplayCue {
    #[cfg_attr(feature = "ts", ts(type = "DisplayId"))]
    pub display: String,
    /// Null: black.
    pub video: Option<VideoCue>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct VideoCue {
    pub block: Id,
    /// In `media` of the show.
    pub media: Id,
    /// Seconds of the video.
    pub at: Seconds,
    /// False: the last picture is held, without sound.
    pub moving: bool,
    /// 0 to 1, over black.
    pub opacity: f32,
    /// 0 to 1, with the fades worked in.
    pub volume: f32,
    pub fit: VideoFit,
    pub focus: Focus,
}

/// The screens and the displays of a show, ready to be asked.
pub(crate) struct Cues {
    length: f64,
    fps_cap: Option<f64>,
    /// Highest first, without the muted ones.
    screens: Vec<Vec<ScreenBlock>>,
    caps: BTreeMap<Id, Option<f64>>,
    clips: BTreeMap<Id, Clip>,
    displays: Vec<DisplayTrack>,
    /// How long each video is. Infinite where nobody knows.
    videos: BTreeMap<Id, f64>,
}

impl Cues {
    pub fn new(show: &Show) -> Cues {
        let read = |clip: &ScreenClip| Some((clip.id.clone(), Clip::from_base64(&clip.data).ok()?));
        let mut cues = Cues::without_clips(show);
        cues.clips = show.screens.clips.iter().filter_map(read).collect();
        cues
    }

    fn without_clips(show: &Show) -> Cues {
        let heard = |track: &&ScreenTrack| !track.muted;
        let track_of = |display: &Display| show.displays.iter().find(|t| t.display == display.id && !t.muted).cloned();
        let duration = |file: &MediaFile| match &file.video {
            Some(video) if video.duration > 0.0 => video.duration,
            _ => f64::INFINITY,
        };
        let videos = show.media.iter().filter(|file| file.kind == MediaKind::Video);
        Cues {
            length: show.length,
            fps_cap: show.screens.fps_cap,
            screens: show.screens.tracks.iter().rev().filter(heard).map(|track| track.blocks.clone()).collect(),
            caps: show.screens.clips.iter().map(|clip| (clip.id.clone(), clip.fps_cap)).collect(),
            clips: BTreeMap::new(),
            displays: displays().iter().filter_map(track_of).collect(),
            videos: videos.map(|file| (file.id.clone(), duration(file))).collect(),
        }
    }

    pub fn update(&mut self, show: &Show) {
        let clips = core::mem::take(&mut self.clips);
        *self = Cues { clips, ..Cues::without_clips(show) };
    }

    pub fn set_clip(&mut self, id: &str, clip: Option<Clip>) {
        match clip {
            Some(clip) => _ = self.clips.insert(id.into(), clip),
            None => _ = self.clips.remove(id),
        }
    }

    pub fn screens(&mut self, sticks: Sticks, seconds: f64) -> ScreenFrame {
        ScreenFrame {
            left: if sticks == Sticks::Right { None } else { self.screen(On::Left, sticks, seconds) },
            right: if sticks == Sticks::Left { None } else { self.screen(On::Right, sticks, seconds) },
        }
    }

    fn screen(&mut self, side: On, sticks: Sticks, seconds: f64) -> Option<ScreenPicture> {
        if !(0.0..self.length).contains(&seconds) {
            return None;
        }
        let playing = |block: &&ScreenBlock| (block.start..block.end).contains(&seconds);
        let own = |block: &&ScreenBlock| playing(block) && (block.on == On::Both || block.on == side);
        let mut block = self.screens.iter().find_map(|blocks| blocks.iter().find(own));
        if sticks != Sticks::Both {
            block = block.or_else(|| self.screens.iter().find_map(|blocks| blocks.iter().find(playing)));
        }
        let block = block?;
        let (id, from, after) = match &block.clip_right {
            Some(id) if side == On::Right => {
                (id, block.from_right.unwrap_or(block.from), block.after_right.unwrap_or(block.after))
            }
            _ => (&block.clip, block.from, block.after),
        };
        let cap = self.caps.get(id)?.or(self.fps_cap);
        let clip = self.clips.get_mut(id)?;
        let index = picture_at((from, block.to), after, cap, clip, seconds - block.start)?;
        Some(*clip.picture(index))
    }

    pub fn displays(&self, seconds: f64) -> Vec<DisplayCue> {
        let cue =
            |track: &DisplayTrack| DisplayCue { display: track.display.clone(), video: self.video(track, seconds) };
        self.displays.iter().map(cue).collect()
    }

    fn video(&self, track: &DisplayTrack, seconds: f64) -> Option<VideoCue> {
        if !(0.0..self.length).contains(&seconds) {
            return None;
        }
        let block = track.blocks.iter().find(|block| (block.start..block.end).contains(&seconds))?;
        let end = block.to.unwrap_or(f64::INFINITY).min(*self.videos.get(&block.media)?);
        let part = end - block.from;
        if part <= 0.0 {
            return None;
        }
        let since = seconds - block.start;
        let (at, moving) = match block.after {
            _ if since < part => (block.from + since, true),
            After::Loop => (block.from + since % part, true),
            After::Hold => (end, false),
            After::Stop => return None,
        };
        let ramp = |time: f64, length: f64| if length > 0.0 { smooth((time / length) as f32) } else { 1.0 };
        let opacity = ramp(since, block.fade_in) * ramp(block.end - seconds, block.fade_out);
        Some(VideoCue {
            block: block.id.clone(),
            media: block.media.clone(),
            at,
            moving,
            opacity,
            volume: if moving { block.volume as f32 * opacity } else { 0.0 },
            fit: block.fit,
            focus: block.focus,
        })
    }
}

/// Which picture of its clip a block shows, `since` seconds after its start.
fn picture_at((from, to): (f64, Option<f64>), after: After, cap: Option<f64>, clip: &Clip, since: f64) -> Option<u32> {
    let (count, rate) = (clip.count(), clip.rate() as f64 / 1000.0);
    let since = match cap {
        Some(cap) if cap > 0.0 => floor(since * cap + NUDGE) / cap,
        _ => since,
    };
    let first = (libm::round(from * rate) as u32).min(count - 1);
    let last = to.map_or(count, |to| (libm::round(to * rate) as u32).clamp(first + 1, count));
    let played = floor(since * rate + NUDGE) as u32;
    let length = last - first;
    match after {
        _ if played < length => Some(first + played),
        After::Loop => Some(first + played % length),
        After::Hold => Some(last - 1),
        After::Stop => None,
    }
}

impl crate::Player {
    /// The screens at a show time, in any order. A player that knows how long sending takes asks for a little later.
    pub fn screens(&mut self, seconds: f64) -> ScreenFrame {
        self.cues.screens(self.sticks, seconds)
    }

    /// The big displays at a show time, in the order of `displays()`.
    pub fn displays(&self, seconds: f64) -> Vec<DisplayCue> {
        self.cues.displays(seconds)
    }

    /// The pictures of a clip in `screens.clips`. None: the menu shows where it would play.
    pub fn set_clip(&mut self, id: &str, clip: Option<Clip>) {
        self.cues.set_clip(id, clip);
    }
}
