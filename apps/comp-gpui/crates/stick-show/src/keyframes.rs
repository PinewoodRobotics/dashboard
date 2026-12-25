//! Fades for the next firmware, interface 5. It is designed and not built, so this may still change.

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;

use serde::Serialize;

use crate::color::Rgb;
use crate::layout::LEDS;
use crate::levels::light_to_next_byte;
use crate::math::{mix, round_to, smooth};
use crate::model::Show;
use crate::player::{Guard, Player, StickFrame, Sticks};
use crate::sound::encode_base64;

/// Seconds between the pictures a fade is checked against.
const RASTER: f64 = 0.01;
/// A stream sends a keyframe this many raster steps apart, with a fade a quarter longer.
const STREAM: usize = 4;
const STREAM_FADE: u16 = 50;
/// Perceptual steps, of 255, a fade may be off.
const TOLERANCE: f32 = 4.0;
const LONGEST: usize = 1638;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyframes {
    pub format: String,
    pub version: u32,
    pub show_id: String,
    pub sticks: StickKeyframes,
}

#[derive(Clone, Debug, Serialize)]
pub struct StickKeyframes {
    pub left: Option<Vec<Keyframe>>,
    pub right: Option<Vec<Keyframe>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyframe {
    /// When the fade starts. Send it slightly ahead.
    pub at: f64,
    pub fade_ms: u16,
    /// 0 linear, 3 smooth step.
    pub easing: u8,
    /// Base64 of 72 bytes, perceptual.
    pub colors: String,
}

type Seen = [[f32; 3]; LEDS];

fn seen(stick: &StickFrame) -> Seen {
    stick.map(|rgb: Rgb| rgb.map(|light| light_to_next_byte(light) as f32))
}

pub fn keyframes(show: &Show, sticks: Sticks) -> Keyframes {
    let mut player = Player::new(show, sticks, Guard::AsShow);
    let count = libm::ceil(show.length / RASTER) as usize + 1;
    let (mut left, mut right) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for i in 0..count {
        let frame = player.frame(i as f64 * RASTER);
        left.push(seen(&frame.left));
        right.push(seen(&frame.right));
    }
    Keyframes {
        format: "flightstick-keyframes".to_owned(),
        version: 1,
        show_id: show.id.clone(),
        sticks: StickKeyframes {
            left: (sticks != Sticks::Right).then(|| fit_fades(&left)),
            right: (sticks != Sticks::Left).then(|| fit_fades(&right)),
        },
    }
}

/// Whether one fade from `from` to the picture at `last` stays close to everything between.
fn follows(pictures: &[Seen], from: &Seen, first: usize, last: usize, easing: u8) -> bool {
    let steps = last - first;
    // Long fades change little from step to step.
    (1..=steps).step_by((steps / 64).max(1)).all(|i| {
        let share = i as f32 / steps as f32;
        let share = if easing == 3 { smooth(share) } else { share };
        (0..LEDS).all(|led| {
            (0..3).all(|c| {
                let shown = mix(from[led][c], pictures[last][led][c], share);
                libm::fabsf(shown - pictures[first + i][led][c]) <= TOLERANCE
            })
        })
    })
}

fn fit_fades(pictures: &[Seen]) -> Vec<Keyframe> {
    let end = pictures.len() - 1;
    let mut out = Vec::new();
    let mut push = |at: usize, fade_ms: u16, easing: u8, to: &Seen| {
        let bytes: Vec<u8> = to.iter().flatten().map(|v| *v as u8).collect();
        out.push(Keyframe { at: round_to(at as f64 * RASTER, 0.001), fade_ms, easing, colors: encode_base64(&bytes) });
    };
    push(0, 0, 0, &pictures[0]);
    let mut shown = pictures[0];
    let mut at = 0;
    while at < end {
        if pictures[at + 1] == shown {
            at += 1;
            continue;
        }
        // Doubles the length while it fits, then closes in on the longest that does.
        let fits =
            |length: usize| [0u8, 3].into_iter().find(|easing| follows(pictures, &shown, at, at + length, *easing));
        let most = (end - at).min(LONGEST);
        let (mut good, mut bad) = (0, most + 1);
        let mut easing = 0;
        let mut length = STREAM.min(most);
        while length < bad {
            match fits(length) {
                Some(found) => (good, easing) = (length, found),
                None => bad = length,
            }
            length = if bad > most { (length * 2).min(most) } else { (good + bad) / 2 };
            if length <= good {
                break;
            }
        }
        if good > STREAM {
            push(at, (good * 10) as u16, easing, &pictures[at + good]);
            shown = pictures[at + good];
            at += good;
        } else {
            let next = (at + STREAM).min(end);
            push(at, STREAM_FADE, 0, &pictures[next]);
            shown = pictures[next];
            at = next;
        }
    }
    out
}
