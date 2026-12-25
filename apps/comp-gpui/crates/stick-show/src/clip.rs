//! Packed screen clips, see src/shows/screen/FORMAT.md.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::sound::decode_base64;

/// 128 x 64 pixels: rows from the top, leftmost pixel in bit 0, as `FB_WRITE` takes them.
pub type ScreenPicture = [u8; 1024];

const HEADER: usize = 36;
const CHECKSUM: usize = 4;
const VERSION: u8 = 1;
const LOOPS: u8 = 1;
const WIDTH: usize = 128;
const HEIGHT: usize = 64;
const MAX_RATE: u32 = 60_000;
const MAX_PICTURES: u32 = 18_000;

/// The text is for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipError(pub String);

impl fmt::Display for ClipError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl core::error::Error for ClipError {}

#[derive(Clone, Copy)]
enum Kind {
    Same,
    Raw,
    Runs,
    Change,
}

/// A clip that is ready to be read at any picture.
#[derive(Clone)]
pub struct Clip {
    packed: Box<[u8]>,
    /// Where each picture starts in `packed`.
    starts: Vec<u32>,
    key_every: u32,
    rate: u32,
    current: Box<ScreenPicture>,
    at: Option<u32>,
}

impl fmt::Debug for Clip {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Clip of {} pictures at {} in 1000 s", self.count(), self.rate)
    }
}

impl Clip {
    /// Checks everything, so that reading a picture cannot fail later.
    pub fn open(packed: &[u8]) -> Result<Clip, ClipError> {
        let error = |text: &str| Err(ClipError(text.to_owned()));
        let half = |at: usize| u16::from_le_bytes([packed[at], packed[at + 1]]);
        let word = |at: usize| u32::from_le_bytes([packed[at], packed[at + 1], packed[at + 2], packed[at + 3]]);
        if packed.len() < HEADER + CHECKSUM || !packed.starts_with(b"FSSC") {
            return error("This is not a screen clip.");
        }
        if packed[4] != VERSION {
            return error("This clip was made by a newer version.");
        }
        let end = packed.len() - CHECKSUM;
        if word(32) as usize != end - HEADER || word(end) != crc32(&packed[..end]) {
            return error("This clip is damaged.");
        }
        let (key_every, rate, count) = (half(6) as u32, word(12), word(16));
        let (loop_start, loop_end) = (word(20), word(24));
        let loop_fits = packed[5] & LOOPS == 0 || loop_start < loop_end && loop_end <= count;
        let is_ours = half(8) as usize == WIDTH && half(10) as usize == HEIGHT;
        if !is_ours
            || !loop_fits
            || key_every == 0
            || !(1..=MAX_RATE).contains(&rate)
            || !(1..=MAX_PICTURES).contains(&count)
        {
            return error("This clip has settings that make no sense.");
        }

        let mut starts = Vec::with_capacity(count as usize);
        let mut at = HEADER;
        for i in 0..count {
            if at + 2 > end {
                return error("This clip has fewer pictures than it says.");
            }
            let (kind, size) = head(half(at));
            let Some(data) = packed[..end].get(at + 2..at + 2 + size) else {
                return error("This clip has fewer pictures than it says.");
            };
            let is_fine = match kind {
                Kind::Same => size == 0,
                Kind::Raw => size == size_of::<ScreenPicture>(),
                Kind::Runs | Kind::Change => size <= size_of::<ScreenPicture>() && lit_runs(data, |_, _| ()).is_some(),
            };
            let is_key = matches!(kind, Kind::Raw | Kind::Runs);
            if !is_fine || (i % key_every == 0 && !is_key) {
                return error("A picture in this clip is damaged.");
            }
            starts.push(at as u32);
            at += 2 + size;
        }
        if at != end {
            return error("This clip has more in it than it says.");
        }
        Ok(Clip { packed: packed.into(), starts, key_every, rate, current: Box::new([0; 1024]), at: None })
    }

    /// The `data` of a clip in a show.
    pub fn from_base64(text: &str) -> Result<Clip, ClipError> {
        Clip::open(&decode_base64(text).unwrap_or_default())
    }

    /// Number of pictures, 1 or more.
    pub fn count(&self) -> u32 {
        self.starts.len() as u32
    }

    /// Pictures in 1000 seconds.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Any order. `&mut` is only for a cache. An index past the end gives the last picture.
    pub fn picture(&mut self, index: u32) -> &ScreenPicture {
        let index = index.min(self.count() - 1);
        let key = index - index % self.key_every;
        let from = match self.at {
            Some(at) if (key..=index).contains(&at) => at + 1,
            _ => key,
        };
        for i in from..=index {
            self.step(i);
        }
        self.at = Some(index);
        &self.current
    }

    fn step(&mut self, index: u32) {
        let at = self.starts[index as usize] as usize;
        let (kind, size) = head(u16::from_le_bytes([self.packed[at], self.packed[at + 1]]));
        let data = &self.packed[at + 2..at + 2 + size];
        match kind {
            Kind::Same => return,
            Kind::Raw => return self.current.copy_from_slice(data),
            Kind::Runs => self.current.fill(0),
            Kind::Change => (),
        }
        lit_runs(data, |from, to| flip(&mut self.current, from, to));
    }
}

fn head(word: u16) -> (Kind, usize) {
    let kind = match word >> 14 {
        0 => Kind::Same,
        1 => Kind::Raw,
        2 => Kind::Runs,
        _ => Kind::Change,
    };
    (kind, (word & 0x3fff) as usize)
}

/// Every second run as the bit indexes it goes from and to. None where the data is cut short or goes past the screen.
fn lit_runs(data: &[u8], mut each: impl FnMut(usize, usize)) -> Option<()> {
    let mut bytes = data.iter().map(|byte| *byte as usize);
    let mut at = 0;
    let mut lit = false;
    while let Some(low) = bytes.next() {
        let run = if low < 128 { low } else { low & 127 | bytes.next()? << 7 };
        let to = at + run;
        if to > WIDTH * HEIGHT {
            return None;
        }
        if lit && run > 0 {
            each(at, to);
        }
        at = to;
        lit = !lit;
    }
    Some(())
}

/// Turns the pixels `from..to` around. There is at least one.
fn flip(picture: &mut ScreenPicture, from: usize, to: usize) {
    let (first, last) = (from / 8, (to - 1) / 8);
    let head = 0xff << (from % 8);
    let tail = 0xff >> (7 - (to - 1) % 8);
    if first == last {
        picture[first] ^= head & tail;
        return;
    }
    picture[first] ^= head;
    picture[first + 1..last].iter_mut().for_each(|byte| *byte ^= 0xff);
    picture[last] ^= tail;
}

/// IEEE 802.3, as in zip and PNG.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut n = 0;
        while n < 256 {
            let mut value = n as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 == 1 { value >> 1 ^ 0xedb8_8320 } else { value >> 1 };
                bit += 1;
            }
            table[n] = value;
            n += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |crc: u32, byte| crc >> 8 ^ TABLE[((crc ^ *byte as u32) & 0xff) as usize])
}
