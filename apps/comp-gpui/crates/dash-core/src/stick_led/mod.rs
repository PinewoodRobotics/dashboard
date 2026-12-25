//! The flightstick LEDs: what each of the 24 shows, from the robot's state and the stick's own
//! input. No I/O and no clock: time comes in with each tick, so it runs the same at 30 or 120 Hz.

pub mod color;
mod engine;
pub mod geometry;
mod looks;
pub mod tuning;

pub use color::{Rgb, device_level, device_rgb, device_shown};
pub use engine::{
    RobotMotion, StickControls, StickInput, StickLedEngine, StickLeds, StickPhase, StickRole,
    driver_relative,
};
pub use geometry::LED_COUNT;

#[cfg(test)]
mod tests;
