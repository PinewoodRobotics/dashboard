//! Every colour, level and timing of the stick lights. Levels are perceptual (0.5 looks half as
//! bright); colours are sRGB hex as a screen shows them.

use super::color::Rgb;

pub const GREEN: u32 = 0x55E600;
/// The HUD's AI path colour, `path_ai_color` in `camera-rig/src/settings.rs`.
pub const AI_BLUE: u32 = 0x1A73FF;
pub const PURPLE: u32 = 0x8F5BFF;
pub const AMBER: u32 = 0xFFA000;
pub const RED: u32 = 0xFF0000;

pub fn green() -> Rgb {
    Rgb::from_srgb_hex(GREEN)
}

pub fn ai_blue() -> Rgb {
    Rgb::from_srgb_hex(AI_BLUE)
}

pub fn purple() -> Rgb {
    Rgb::from_srgb_hex(PURPLE)
}

pub fn amber() -> Rgb {
    Rgb::from_srgb_hex(AMBER)
}

pub fn red() -> Rgb {
    Rgb::from_srgb_hex(RED)
}

pub const SPINNER_PERIOD_S: f64 = 1.2;
pub const SPINNER_BACKGROUND: f32 = 0.10;
pub const SPINNER_HEAD: f32 = 0.75;
pub const SPINNER_HEAD_LEDS: f32 = 1.3;
pub const SPINNER_TAIL_LEDS: f32 = 4.5;
pub const SPINNER_TAIL_LEVEL: f32 = 0.55;
pub const SPINNER_FADE_IN_S: f64 = 0.5;
/// How long after launch the spinner waits, so a robot that is already there boots straight in.
pub const LAUNCH_GRACE_S: f64 = 0.6;

pub const SPREAD_MM_PER_S: f32 = 320.0;
pub const SPREAD_EDGE_MM: f32 = 45.0;
pub const BOOT_BRIGHTEN_S: f64 = 0.45;
pub const BOOT_WHITE_DELAY_S: f64 = 0.3;
/// Behind the white front, the colour front follows this much later.
pub const GROW_COLOR_LAG_S: f64 = 0.4;
pub const BOOT_GREEN_HOLD_S: f64 = 0.3;
pub const BOOT_FADE_OUT_S: f64 = 1.1;
pub const BOOT_SETTLE_S: f64 = 0.6;

pub const CROSSFADE_S: f64 = 0.5;
pub const DISABLE_FADE_S: f64 = 0.9;
pub const FAULT_IN_S: f64 = 0.2;
pub const ESTOP_RELEASE_S: f64 = 0.8;
pub const LEAVE_AI_OUT_S: f64 = 0.4;
pub const LEAVE_AI_DARK_S: f64 = 0.12;
pub const LEAVE_AI_IN_S: f64 = 0.5;
/// Robot data may pause this long before the stick shows the link as lost.
pub const STALE_GRACE_S: f64 = 1.0;

pub const HUMAN_LEVEL: f32 = 1.0;
pub const AI_LEVEL: f32 = 1.0;
pub const AI_RIPPLE_DEPTH: f32 = 0.18;
pub const AI_RIPPLE_PERIOD_S: f64 = 2.4;
pub const AI_RIPPLE_WAVELENGTH_MM: f32 = 260.0;
pub const HOLD_LEVEL: f32 = 0.42;
pub const HOLD_BREATH_DEPTH: f32 = 0.35;
pub const HOLD_BREATH_PERIOD_S: f64 = 4.0;
pub const TEST_LEVEL: f32 = 0.42;
pub const FAULT_LOW: f32 = 0.22;
pub const FAULT_PULSE_PERIOD_S: f64 = 1.1;
pub const ESTOP_LEVEL: f32 = 1.0;

pub const HIGHLIGHT_MAX: f32 = 0.92;
pub const RING_LOBE_LEDS: f32 = 1.25;
pub const PUSH_DEADBAND: f32 = 0.06;
pub const TWIST_DEADBAND: f32 = 0.12;
pub const TWIST_MAX: f32 = 0.7;
pub const TEST_INPUT_GAIN: f32 = 0.7;

pub const FLASH_DECAY_S: f64 = 0.18;
pub const FLASH_SUSTAIN: f32 = 0.45;
pub const FLASH_RELEASE_S: f64 = 0.12;

pub const MOTION_SMOOTH_S: f64 = 0.12;
pub const HEADING_SMOOTH_S: f64 = 0.05;
pub const SPEED_DEADBAND_MPS: f32 = 0.15;
pub const SPEED_FULL_MPS: f32 = 3.5;
pub const OMEGA_DEADBAND: f32 = 0.08;
pub const OMEGA_FULL: f32 = 3.0;
pub const COMET_HEAD_LEDS: f32 = 1.0;
pub const COMET_TAIL_LEDS: f32 = 3.0;
pub const COMET_TAIL_LEVEL: f32 = 0.45;
