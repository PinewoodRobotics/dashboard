//! From light to what a stick takes. `conformance/levels.json` checks this and the TypeScript of the studio.

use crate::color::encode;

/// The highest level the firmware takes.
pub const TOP_LEVEL: u8 = 99;

/// The level, 0 to 99, for one channel of linear light: the sRGB byte, scaled without gamma. `#55e600` is (33, 89, 0).
pub fn light_to_level(light: f32) -> u8 {
    let byte = libm::roundf(encode(light.clamp(0.0, 1.0)) * 255.0);
    libm::roundf(byte * TOP_LEVEL as f32 / 255.0) as u8
}

/// The perceptual byte from which the next firmware makes the same level.
#[cfg(feature = "next-f2")]
pub fn light_to_next_byte(light: f32) -> u8 {
    let level = light_to_level(light);
    let mut byte = libm::roundf(255.0 * libm::sqrtf(encode(light.clamp(0.0, 1.0)))) as u8;
    while drive_level(byte) < level {
        byte += 1;
    }
    while drive_level(byte) > level {
        byte -= 1;
    }
    byte
}

/// The integers of the next firmware's design.
#[cfg(feature = "next-f2")]
fn drive_level(byte: u8) -> u8 {
    let n = byte as u64 * 257;
    let drive = (((n * n) >> 16) * 1584 + 32768) >> 16;
    ((drive + 8) >> 4) as u8
}

#[cfg(all(test, feature = "next-f2"))]
mod tests {
    use super::*;

    #[test]
    fn the_next_firmware_makes_the_same_levels() {
        for i in 0..=10_000 {
            let light = i as f32 / 10_000.0;
            let byte = light_to_next_byte(light);
            assert_eq!(drive_level(byte), light_to_level(light), "{light}");
            assert!((byte as f32 - 255.0 * encode(light).sqrt()).abs() < 2.0, "{light}");
        }
    }
}
