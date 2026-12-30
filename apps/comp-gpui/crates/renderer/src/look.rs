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
pub const PARKED_GROUND_SORT_BIAS: f32 = -3.5e4;
pub const FUEL_MAP_SORT_BIAS: f32 = -3.2e4;
pub const ROBOT_SHADOW_SORT_BIAS: f32 = -3.0e4;
pub const OTHERS_HALO_SORT_BIAS: f32 = -2.5e4;
pub const PATH_SORT_BIAS: f32 = -2.0e4;
pub const OTHERS_SORT_BIAS: f32 = -1.5e4;
pub const OTHERS_DEPTH_SORT_BIAS: f32 = -1.4e4;
/// Barely apart, so that see-through structures come one after the other from far to near, each
/// with its depth right before its surface.
pub const GHOST_DEPTH_SORT_BIAS: f32 = -1.0e4;
pub const GHOST_SURFACE_SORT_BIAS: f32 = GHOST_DEPTH_SORT_BIAS + 0.01;
pub const GLASS_DEPTH_SORT_BIAS: f32 = -1.0e3;

const FIELD_DARKEST: [u8; 3] = [0x6e, 0x6e, 0x6c];
const FIELD_LIGHTEST: [u8; 3] = [0xbd, 0xbb, 0xb6];
const FIELD_RED: [u8; 3] = [0xb4, 0x46, 0x40];
const FIELD_BLUE: [u8; 3] = [0x48, 0x6c, 0xbc];
/// The guardrails, darker than the structures so that their posts read as a quiet dotted line.
const RAIL: [u8; 3] = [0x86, 0x87, 0x88];
const TAPE_WHITE: [u8; 3] = [0xb0, 0xb4, 0xba];
const TAPE_BLACK: [u8; 3] = [0x4a, 0x4d, 0x53];
const TAPE_RED: [u8; 3] = [0x9c, 0x4a, 0x46];
const TAPE_BLUE: [u8; 3] = [0x45, 0x62, 0x9c];

const ROBOT_SATURATION: f32 = 0.6;
const ROBOT_DARKEST: f32 = 0.1;
const ROBOT_LIGHTEST: f32 = 0.85;
const ROBOT_GREEN: [u8; 3] = [0x57, 0xa3, 0x5f];
pub const BACKGROUND: Color = Color::srgb_u8(0, 0, 0);

/// The brand green of the display, `theme::ACCENT` of the app. `robot.wesl` lights the bumper so
/// that its top shows this color where the key light falls on it.
pub const BUMPER: [u8; 3] = [0x70, 0xcd, 0x35];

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

/// The feet of the guardrails, which stand where one section of them meets the next.
pub fn is_rail_foot(cad: Color) -> bool {
    matches!(paint(cad), Paint::Neutral(light) if light > 0.65 && light < 0.75)
}

/// The tape that holds the structures down on the carpet.
pub fn is_hook_tape(cad: Color) -> bool {
    matches!(paint(cad), Paint::Neutral(light) if light > 0.35 && light < 0.45)
}

pub fn robot_color(cad: Color) -> [u8; 3] {
    let LinearRgba {
        red, green, blue, ..
    } = cad.to_linear();
    if green > 1.6 * red && green > 1.6 * blue {
        return ROBOT_GREEN;
    }
    let Srgba {
        red, green, blue, ..
    } = cad.to_srgba();
    let gray = luminance([red, green, blue]);
    [red, green, blue].map(|c| {
        let muted = gray + (c - gray) * ROBOT_SATURATION;
        let lifted = ROBOT_DARKEST + (ROBOT_LIGHTEST - ROBOT_DARKEST) * muted;
        (lifted.clamp(0.0, 1.0) * 255.0) as u8
    })
}
