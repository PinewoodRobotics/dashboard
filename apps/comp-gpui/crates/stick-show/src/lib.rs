//! Light shows for the two flight sticks.
//!
//! `read_show` turns the text of a file into a `Show`, `Player` draws it: show time in seconds in, linear light for 24
//! lights a stick out. Nothing here knows a clock, a thread, a file or a sound.
//!
//! ```
//! # let text = stick_show::write_show(&stick_show::sample_show());
//! let read = stick_show::read_show(&text)?;
//! let mut player = stick_show::Player::new(&read.show, stick_show::Sticks::Both, stick_show::Guard::AsShow);
//! let frame = player.frame(1.5);
//! assert!(frame.left.iter().flatten().all(|light| (0.0..=1.0).contains(light)));
//! # Ok::<(), stick_show::ReadError>(())
//! ```

#![cfg_attr(not(feature = "ts"), no_std)]

extern crate alloc;

mod catalog;
mod clip;
mod color;
mod cues;
#[cfg(feature = "export")]
mod export;
mod grid;
mod guard;
pub mod json;
#[cfg(feature = "next-f2")]
mod keyframes;
mod layout;
mod levels;
mod look;
mod math;
mod media;
mod model;
mod patterns;
mod place;
mod player;
mod read;
mod sample;
mod sound;
mod vary;

pub use catalog::*;
pub use clip::{Clip, ClipError, ScreenPicture};
pub use color::{Rgb, encode as encode_srgb};
pub use cues::{DisplayCue, ScreenFrame, VideoCue};
#[cfg(feature = "export")]
pub use export::bake;
#[cfg(feature = "next-f2")]
pub use keyframes::{Keyframe, Keyframes, StickKeyframes, keyframes};
pub use layout::*;
pub use levels::light_to_level;
pub use media::*;
pub use model::*;
pub use player::{Frame, Guard, Player, Sketch, StickFrame, Sticks};
pub use read::*;
pub use sample::*;
pub use vary::vary;
