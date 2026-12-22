//! The colors and draw order of the heads-up view. Its light, fog and floor are in `look.wesl` and
//! `field.wesl`.

use bevy::prelude::*;

/// The robot model's origin is this far above the bottom of its wheels. The field is lowered
/// rather than the robot raised, which keeps the parked close-up framed as it was designed.
pub const CARPET_Y: f32 = -0.053;

/// Added to the view distance that sorts translucent meshes; lower is drawn earlier. Clear
/// panels come last, sorted by their real distance.
pub const DEPTH_SORT_BIAS: f32 = -6.0e4;
pub const SURFACE_SORT_BIAS: f32 = -5.0e4;
pub const FOOTPRINT_SORT_BIAS: f32 = -4.0e4;
pub const PARKED_GROUND_SORT_BIAS: f32 = -3.5e4;
pub const ROBOT_SHADOW_SORT_BIAS: f32 = -3.0e4;
pub const OTHERS_HALO_SORT_BIAS: f32 = -2.5e4;
pub const PATH_SORT_BIAS: f32 = -2.0e4;
pub const OTHERS_SORT_BIAS: f32 = -1.5e4;
pub const GHOST_DEPTH_SORT_BIAS: f32 = -1.0e4;
pub const GHOST_SURFACE_SORT_BIAS: f32 = -0.5e4;
pub const GLASS_DEPTH_SORT_BIAS: f32 = -1.0e3;

const FIELD_DARKEST: [u8; 3] = [0x9e, 0x9d, 0x9b];
const FIELD_LIGHTEST: [u8; 3] = [0xbd, 0xbb, 0xb6];
const FIELD_RED: [u8; 3] = [0xb4, 0x46, 0x40];
const FIELD_BLUE: [u8; 3] = [0x48, 0x6c, 0xbc];
/// The guardrails, darker than the structures so that their posts read as a quiet dotted line.
const RAIL: [u8; 3] = [0x86, 0x87, 0x88];
const TAPE_WHITE: [u8; 3] = [0xb0, 0xb4, 0xba];
const TAPE_BLACK: [u8; 3] = [0x4a, 0x4d, 0x53];
const TAPE_RED: [u8; 3] = [0x9c, 0x4a, 0x46];
const TAPE_BLUE: [u8; 3] = [0x45, 0x62, 0x9c];

/// The robot in three values only, so that its many small parts read as one shape: the light
/// frame, the mid-gray mechanisms in it and the bumper.
const ROBOT_FRAME: [u8; 3] = [0xb6, 0xb6, 0xb3];
const ROBOT_MECHANISM: [u8; 3] = [0x86, 0x88, 0x8b];
const ROBOT_FRAME_FROM: f32 = 0.5;
pub const BACKGROUND: Color = Color::srgb_u8(0x1e, 0x20, 0x23);

/// The brand green, `theme::BRAND_GREEN` of the app, at three quarters of its chroma, which the
/// key light brings back up to its brightness on top.
pub const BUMPER: [u8; 3] = [0x73, 0xb2, 0x52];

enum Paint {
    Red,
    Blue,
    /// Gray or close to it, with its sRGB luminance.
    Neutral(f32),
}

fn paint(cad: Color) -> Paint {
    let Srgba {
        red, green, blue, ..
    } = cad.to_srgba();
    if red > green + 0.3 && red > blue + 0.3 && green < 0.3 {
        Paint::Red
    } else if blue > red + 0.3 && blue > green + 0.3 {
        Paint::Blue
    } else {
        Paint::Neutral(luminance([red, green, blue]))
    }
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn field_color(cad: Color) -> [u8; 3] {
    match paint(cad) {
        Paint::Red => FIELD_RED,
        Paint::Blue => FIELD_BLUE,
        Paint::Neutral(light) => std::array::from_fn(|i| {
            let [dark, bright] = [FIELD_DARKEST, FIELD_LIGHTEST].map(|end| f32::from(end[i]));
            (dark + (bright - dark) * light).round() as u8
        }),
    }
}

pub fn rail_color(cad: Color) -> Option<[u8; 3]> {
    matches!(paint(cad), Paint::Neutral(_)).then_some(RAIL)
}

/// The color of tape on the carpet, and its place in the order the tapes cross in. `None` if
/// nothing of that CAD color is stuck to the carpet.
pub fn tape_color(cad: Color) -> Option<([u8; 3], u8)> {
    match paint(cad) {
        Paint::Red => Some((TAPE_RED, 1)),
        Paint::Blue => Some((TAPE_BLUE, 1)),
        Paint::Neutral(light) if light > 0.95 => Some((TAPE_WHITE, 2)),
        Paint::Neutral(light) if light < 0.25 => Some((TAPE_BLACK, 0)),
        Paint::Neutral(_) => None,
    }
}

/// The tape that holds the structures down on the carpet.
pub fn is_hook_tape(cad: Color) -> bool {
    matches!(paint(cad), Paint::Neutral(light) if light > 0.35 && light < 0.45)
}

pub fn robot_color(cad: Color) -> [u8; 3] {
    let Srgba {
        red, green, blue, ..
    } = cad.to_srgba();
    if luminance([red, green, blue]) >= ROBOT_FRAME_FROM {
        ROBOT_FRAME
    } else {
        ROBOT_MECHANISM
    }
}

pub fn robot_glass_color() -> [u8; 3] {
    ROBOT_MECHANISM
}
