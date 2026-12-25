use alloc::vec::Vec;

use sha2::{Digest, Sha256};

use crate::layout::LEDS;
use crate::levels::{TOP_LEVEL, light_to_level};
use crate::model::Show;
use crate::player::{Guard, Player, Sticks};
use crate::read::write_show;

/// The show as frames of levels, for testing a player. FORMAT.md describes the bytes.
pub fn bake(show: &Show, fps: u8, sticks: Sticks) -> Vec<u8> {
    let fps = fps.max(1);
    let mut player = Player::new(show, sticks, Guard::AsShow);
    let count = libm::ceil(show.length * fps as f64 - 1e-9) as u32;
    let (which, stick_count) = match sticks {
        Sticks::Left => (1, 1),
        Sticks::Right => (2, 1),
        Sticks::Both => (3, 2),
    };
    let mut out = Vec::with_capacity(32 + count as usize * stick_count * LEDS * 3);
    out.extend(b"FSF1");
    out.extend(1u16.to_le_bytes());
    out.extend([fps, which, LEDS as u8, TOP_LEVEL, 0, 0]);
    out.extend(count.to_le_bytes());
    out.extend((libm::round(show.length * 1000.0) as u32).to_le_bytes());
    out.extend(&Sha256::digest(write_show(show).as_bytes())[..12]);
    for n in 0..count {
        let frame = player.frame(n as f64 / fps as f64);
        let left = (sticks != Sticks::Right).then_some(&frame.left);
        let right = (sticks != Sticks::Left).then_some(&frame.right);
        let lights = left.into_iter().chain(right).flatten().flatten();
        out.extend(lights.map(|light| light_to_level(*light)));
    }
    out
}
