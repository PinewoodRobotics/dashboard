//! The robot-to-dashboard contract `dash/1.0` (`.specs/robot-telemetry.md`): its wire format, the
//! model the screens read, and commands to the robot.

pub mod auto_select;
pub mod clock;
pub mod command;
pub mod model;
pub mod replay;
pub mod time_format;
pub mod wire;

pub use clock::Clock;
pub use model::{ClockView, DashModel, Link, Notice, PathShown, RobotView, Sample};
pub use wire::DriveState;
