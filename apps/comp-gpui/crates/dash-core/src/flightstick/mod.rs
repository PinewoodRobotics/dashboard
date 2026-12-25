//! The F2 custom firmware's host protocol for the flightstick LEDs: output reports, the input
//! report and its status pages, detection, and the per-interface backends. No I/O: a
//! [`session::Transport`] brings the reports in and out.

pub mod backend;
pub mod input;
pub mod report;
pub mod session;

pub const VID: u16 = 0x10F5;
pub const PID: u16 = 0x7055;
pub const USAGE_PAGE: u16 = 0x01;
pub const USAGE_JOYSTICK: u16 = 0x04;
