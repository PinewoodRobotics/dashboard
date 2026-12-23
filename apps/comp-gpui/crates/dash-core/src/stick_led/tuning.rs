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

pub fn auto_crest() -> Rgb {
    Rgb::from_srgb_hex(AUTO_CREST)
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
/// The ring while waiting for the robot, when the spinner may not move.
pub const STILL_WAITING_LEVEL: f32 = 0.3;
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

pub const DISABLE_FADE_S: f64 = 0.9;
/// The disable fade drains inward over this soft an edge, so it still reads as a fade.
pub const DISABLE_EDGE_MM: f32 = 200.0;
pub const FAULT_IN_S: f64 = 0.3;
pub const TEST_IN_S: f64 = 0.6;
pub const TEST_IN_EDGE_MM: f32 = 40.0;
/// Into HUMAN, green runs out from one point of the ring, where the stick is pushed or else in
/// front of the driver, and climbs the grip; the old look goes dark just ahead of it.
pub const WAVE_S: f64 = 0.6;
pub const WAVE_HEAD_START_MM: f32 = 40.0;
pub const WAVE_EDGE_MM: f32 = 60.0;
pub const WAVE_DARK_MM: f32 = 60.0;
pub const WAVE_FADE_S: f64 = 0.2;
pub const WAVE_FADE_DEPTH: f32 = 0.5;
/// Robot data may pause this long before the stick shows the link as lost.
pub const STALE_GRACE_S: f64 = 1.0;

pub const HUMAN_LEVEL: f32 = 1.0;

pub const FSD_LEVEL: f32 = 1.0;
pub const FSD_RIPPLE_DEPTH: f32 = 0.18;
pub const FSD_RIPPLE_PERIOD_S: f64 = 2.4;
pub const FSD_RIPPLE_WAVELENGTH_MM: f32 = 260.0;

/// AUTO streams sharp crests out from the base over a deeper blue, where FSD only swells.
pub const AUTO_LEVEL: f32 = 0.62;
pub const AUTO_CREST_PERIOD_S: f64 = 0.8;
pub const AUTO_CREST_WAVELENGTH_MM: f32 = 150.0;
pub const AUTO_CREST_SHARPNESS: i32 = 4;
pub const AUTO_CREST: u32 = 0x4CC8FF;

pub const HOLD_FLOOR: f32 = 0.3;
pub const HOLD_ORBIT_PERIOD_S: f64 = 3.0;
pub const HOLD_DOTS: usize = 2;
pub const HOLD_DOT_LEDS: f32 = 1.1;
pub const HOLD_TRAIL_LEDS: f32 = 2.6;
pub const HOLD_TRAIL_LEVEL: f32 = 0.6;
pub const HOLD_DOT_WHITE: f32 = 0.3;
pub const HOLD_LOOP_DOT_MM: f32 = 30.0;
pub const HOLD_LOOP_TRAIL_MM: f32 = 80.0;

pub const TEST_FLOOR: f32 = 0.28;
pub const TEST_SCAN_PERIOD_S: f64 = 2.2;
pub const TEST_SCAN_MM: f32 = 30.0;
pub const TEST_SCAN_TRAIL_MM: f32 = 70.0;
pub const TEST_SCAN_TRAIL_LEVEL: f32 = 0.55;

pub const FAULT_FLOOR: f32 = 0.38;
pub const FAULT_BEACON_PERIOD_S: f64 = 0.9;
pub const FAULT_BEACON_ARMS: usize = 2;
pub const FAULT_BEACON_LEDS: f32 = 1.7;
/// One lap of the grip chase is one wig-wag of the buttons, left and right.
pub const FAULT_CHASE_PERIOD_S: f64 = 1.2;
pub const FAULT_CHASE_MM: f32 = 40.0;
pub const FAULT_CHASE_TRAIL_MM: f32 = 90.0;
pub const FAULT_CHASE_TRAIL_LEVEL: f32 = 0.55;
pub const FAULT_WIGWAG_SHARPNESS: f32 = 2.5;

pub const ESTOP_FLOOR: f32 = 0.58;
pub const ESTOP_CORE: f32 = 0.68;
pub const ESTOP_SHOCK_MM_PER_S: f32 = 420.0;
pub const ESTOP_SHOCK_MM: f32 = 45.0;
pub const ESTOP_SHOCK_WHITE: f32 = 0.75;
/// Behind the shockwave the full red relaxes into the heartbeat over this distance.
pub const ESTOP_SHOCK_SETTLE_MM: f32 = 110.0;
pub const ESTOP_BEAT_START_S: f64 = 0.75;
pub const ESTOP_BEAT_PERIOD_S: f64 = 0.85;
pub const ESTOP_BEAT_GAP_S: f64 = 0.22;
pub const ESTOP_BEAT_SECOND: f32 = 0.7;
pub const ESTOP_BEAT_MM_PER_S: f32 = 620.0;
pub const ESTOP_BEAT_MM: f32 = 70.0;
/// Each beat runs a little white-hot, hotter as it lands on the ring.
pub const ESTOP_BEAT_WHITE: f32 = 0.2;
pub const ESTOP_BEAT_CORE_WHITE: f32 = 0.35;
/// As each first beat lands, two sweeps split from the far side of the ring and meet in front of
/// the driver.
pub const ESTOP_SWEEP_S: f64 = 0.4;
pub const ESTOP_SWEEP_LEDS: f32 = 1.3;
pub const ESTOP_SWEEP_WHITE: f32 = 0.3;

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
